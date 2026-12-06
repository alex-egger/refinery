//! Cargo process execution with wall-clock timeouts and process-group cleanup on cancellation.

use std::{process::Stdio, time::Duration};

use rig::tool::ToolExecutionError;
use tokio::{io::AsyncReadExt, process::Command};

use crate::loop_v1::tools::workspace::{
	is_isolated_worktree, shared_host_target_dir, workspace_root,
};

use super::super::process_tree::{ProcessTree, isolate};

pub(super) fn env_timeout(var: &str, default_secs: u64) -> Duration {
	let secs = std::env::var(var)
		.ok()
		.and_then(|v| v.trim().parse::<u64>().ok())
		.filter(|&s| s > 0)
		.unwrap_or(default_secs);
	Duration::from_secs(secs)
}

/// Run one cargo command in the workspace, and take its whole process tree down if it is
/// cancelled (`Ctrl+C`) or times out, so no orphaned `rustc` or looping test binary holds
/// `target/.cargo-lock`.
pub(super) async fn run_cargo_command(
	args: &[&str],
	timeout: Duration,
	label: &str,
) -> Result<std::process::Output, ToolExecutionError> {
	let active_root = workspace_root();
	let mut cmd = Command::new("cargo");
	cmd.args(args)
		.current_dir(&active_root)
		.stdin(Stdio::null())
		.stdout(Stdio::piped())
		.stderr(Stdio::piped())
		.kill_on_drop(true);
	if is_isolated_worktree() && std::env::var_os("CARGO_TARGET_DIR").is_none() {
		cmd.env("CARGO_TARGET_DIR", shared_host_target_dir());
	}
	isolate(&mut cmd);

	let mut child = cmd
		.spawn()
		.map_err(|e| ToolExecutionError::other(format!("failed to spawn `{label}`: {e}")))?;
	let (stdout, stderr) = match (child.stdout.take(), child.stderr.take()) {
		(Some(stdout), Some(stderr)) => (stdout, stderr),
		_ => {
			return Err(ToolExecutionError::other(format!(
				"`{label}` pipes missing"
			)));
		}
	};
	// The child stays here, alive, so a timeout can take its whole tree down.
	let mut tree = ProcessTree::new(&child);
	let output = async {
		let (status, stdout, stderr) =
			tokio::join!(child.wait(), read_all(stdout), read_all(stderr));
		Ok::<_, std::io::Error>((status?, stdout?, stderr?))
	};

	match tokio::time::timeout(timeout, output).await {
		Ok(output) => {
			let (status, stdout, stderr) = output
				.map_err(|e| ToolExecutionError::other(format!("`{label}` I/O error: {e}")))?;
			tree.disarm();
			Ok(std::process::Output {
				status,
				stdout,
				stderr,
			})
		}
		Err(_) => Err(ToolExecutionError::other(format!(
			"`{label}` timed out after {}s and was terminated (check for infinite loops or deadlocks)",
			timeout.as_secs()
		))),
	}
}

async fn read_all<R: tokio::io::AsyncRead + Unpin>(mut pipe: R) -> std::io::Result<Vec<u8>> {
	let mut bytes = Vec::new();
	pipe.read_to_end(&mut bytes).await?;
	Ok(bytes)
}

pub(super) fn combine_raw_streams(stdout: &str, stderr: &str) -> String {
	if stderr.trim().is_empty() {
		stdout.to_string()
	} else if stdout.trim().is_empty() {
		stderr.to_string()
	} else {
		format!("=== stdout ===\n{stdout}\n=== stderr ===\n{stderr}")
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn env_timeout_falls_back_to_default_for_unset_or_zero() {
		assert_eq!(
			env_timeout("LOOP_NONEXISTENT_TIMEOUT_TEST_VAR", 180),
			Duration::from_secs(180)
		);
	}

	#[cfg(unix)]
	#[tokio::test]
	async fn process_group_guard_terminates_hung_subprocess_on_timeout() {
		let mut cmd = Command::new("sh");
		cmd.args(["-c", "sleep 30"])
			.stdin(Stdio::null())
			.stdout(Stdio::piped())
			.stderr(Stdio::piped())
			.kill_on_drop(true)
			.process_group(0);

		let child = cmd.spawn().unwrap();
		let tree = ProcessTree::new(&child);

		let timed =
			tokio::time::timeout(Duration::from_millis(80), child.wait_with_output()).await;
		assert!(timed.is_err(), "sleep 30 must time out after 80ms");
		drop(tree);
	}

	#[cfg(windows)]
	#[tokio::test]
	async fn process_tree_guard_runs_on_a_hung_command() {
		let mut cmd = Command::new("cmd");
		cmd.args(["/C", "ping -n 30 127.0.0.1"])
			.stdin(Stdio::null())
			.stdout(Stdio::piped())
			.stderr(Stdio::piped())
			.kill_on_drop(true);

		let mut child = cmd.spawn().unwrap();
		let tree = ProcessTree::new(&child);
		let timed = tokio::time::timeout(Duration::from_millis(1500), child.wait()).await;
		assert!(timed.is_err(), "30 pings must take longer than 1.5s");
		drop(tree);
	}
}
