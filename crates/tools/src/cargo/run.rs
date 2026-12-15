//! Cargo process execution with wall-clock timeouts and process-group cleanup on cancellation.

use std::{process::Stdio, time::Duration};

use rig::tool::ToolExecutionError;
use tokio::{io::AsyncReadExt, process::Command};

use crate::workspace::{is_isolated_worktree, shared_host_target_dir, workspace_root};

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
	// Cargo runs build scripts and test binaries, which read the environment they are given,
	// so cargo is not told this run's keys: it inherits only what
	// [`refinery_base::keys::child_environment`] keeps.
	cmd.env_clear();
	cmd.envs(refinery_base::keys::child_environment());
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
mod tests;
