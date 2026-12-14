//! Arbitrary shell execution with mandatory one-shot interactive approval.

use refinery_base::tool_impl;
use std::{collections::VecDeque, path::Path, process::Stdio, sync::Mutex, time::Duration};

use rig::tool::ToolExecutionError;
use serde::Deserialize;
use serde_json::json;
use tokio::{io::AsyncReadExt, process::Command};

use super::process_tree::{ProcessTree, isolate};
use super::{
	approval::{ApprovalDecision, request_shell_approval},
	unattended::ShellDecision,
	workspace::{
		active_verify_tracker, current_interactive_session, current_task_context,
		display_relative, resolve_workspace_path, workspace_root,
	},
};

const DEFAULT_TIMEOUT_SECS: u64 = 60;
pub const MAX_TIMEOUT_SECS: u64 = 300;
/// How long a command waits for the user whatever they picked for its run time: a person has
/// to read it. Past it the command is refused.
const APPROVAL_WAIT: Duration = Duration::from_secs(600);
const STREAM_CAP: usize = 32 * 1024;
/// How many of the last commands `$` in the composer offers again.
const RECENT_CAP: usize = 12;

static RECENT_COMMANDS: Mutex<VecDeque<String>> = Mutex::new(VecDeque::new());

/// Remember a command for `$` in the composer, as a shell remembers what was entered. Only its
/// first line is kept, and the same one twice in a row is not kept twice.
pub fn note_recent_command(command: &str) {
	let Some(first) = command
		.lines()
		.next()
		.map(str::trim)
		.filter(|line| !line.is_empty())
	else {
		return;
	};
	let Ok(mut recent) = RECENT_COMMANDS.lock() else {
		return;
	};
	if recent.back().is_some_and(|last| last == first) {
		return;
	}
	recent.push_back(first.to_string());
	while recent.len() > RECENT_CAP {
		recent.pop_front();
	}
}

/// The last commands, newest last.
pub fn recent_commands() -> Vec<String> {
	RECENT_COMMANDS
		.lock()
		.map(|recent| recent.iter().cloned().collect())
		.unwrap_or_default()
}

/// A command the user typed themselves, as it is shown and as the model reads it.
pub struct OwnCommandOutput {
	/// The transcript's copy, in the words the `shell` tool uses.
	pub shown: String,
	/// The model's copy.
	pub model: String,
}

/// Run a command the user typed in the composer (`$ cargo test`). It is theirs, so it asks
/// for nothing, and it runs at the root of the session's workspace.
pub async fn run_own_command(
	command: String,
	timeout: Duration,
) -> Result<OwnCommandOutput, ToolExecutionError> {
	if command.trim().is_empty() {
		return Err(ToolExecutionError::other("`command` must not be empty"));
	}
	if command.contains('\0') {
		return Err(ToolExecutionError::other(
			"`command` must not contain NUL bytes",
		));
	}
	note_recent_command(&command);
	active_verify_tracker().record_untracked_mutation();
	let output = run_process(&command, &workspace_root(), timeout).await?;
	Ok(OwnCommandOutput {
		shown: format!("{}{}", status_words(output.status), streams(&output)),
		model: render_for_model(&command, &output),
	})
}

#[derive(Debug, Deserialize)]
pub struct ShellArgs {
	pub command: String,
	#[serde(default)]
	pub cwd: Option<String>,
	#[serde(default)]
	pub timeout_secs: Option<u64>,
}

pub struct Shell;

tool_impl! {
	Shell {
		name: "shell",
		args: ShellArgs,
		description: "Run a shell command once the user approves it in the terminal; bounded output and timeout.",
		parameters: json!({
					"type": "object",
					"required": ["command"],
					"properties": {
						"command": { "type": "string", "description": "Exact command for /bin/sh -c (cmd /C on Windows)" },
						"cwd": { "type": "string", "description": "Workspace-relative working directory (default '.')" },
						"timeout_secs": { "type": "integer", "minimum": 1, "maximum": 300, "description": "How long the command may run, in seconds (default 60)" }
					}
				}),
		call: args => shell_exec(args).await,
	}
}

pub async fn shell_exec(args: ShellArgs) -> Result<String, ToolExecutionError> {
	if args.command.trim().is_empty() {
		return Err(ToolExecutionError::other("`command` must not be empty"));
	}
	if args.command.contains('\0') {
		return Err(ToolExecutionError::other(
			"`command` must not contain NUL bytes",
		));
	}
	// A person answers where there is a session to ask. Where there is none, an unattended run
	// may have said in advance what this role may run; with no policy, the command is refused.
	let session_id = match current_interactive_session() {
		Some(session_id) => Some(session_id),
		None => match crate::unattended::unattended_policy() {
			Some(policy) => {
				let role = current_task_context().and_then(|context| context.role);
				if let ShellDecision::Denied(reason) =
					policy.decide(role.as_deref(), &args.command)
				{
					return Err(ToolExecutionError::permission_denied(format!(
						"shell did not run: {reason}"
					)));
				}
				None
			}
			None => {
				return Err(ToolExecutionError::permission_denied(
					"shell requires interactive HITL approval; headless/delegated commands are refused",
				));
			}
		},
	};
	let raw_cwd = args.cwd.as_deref().unwrap_or(".");
	if Path::new(raw_cwd).is_absolute() {
		return Err(ToolExecutionError::permission_denied(
			"`cwd` must be workspace-relative",
		));
	}
	let cwd = resolve_workspace_path(raw_cwd)?;
	if !cwd.is_dir() {
		return Err(ToolExecutionError::other(format!(
			"'{}' is not a directory",
			cwd.display()
		)));
	}
	let timeout_secs = args
		.timeout_secs
		.unwrap_or(DEFAULT_TIMEOUT_SECS)
		.clamp(1, MAX_TIMEOUT_SECS);
	let timeout = Duration::from_secs(timeout_secs);
	if let Some(session_id) = session_id {
		let wait = request_shell_approval(
			session_id,
			args.command.clone(),
			display_relative(&cwd),
			timeout_secs,
		)
		.map_err(|refusal| ToolExecutionError::permission_denied(refusal.to_string()))?;
		let approval_wait = timeout.max(APPROVAL_WAIT);
		let resolution = match tokio::time::timeout(approval_wait, wait.wait()).await {
			Ok(Ok(resolution)) => resolution,
			Ok(Err(error)) => return Err(error.into()),
			Err(_) => {
				return Err(ToolExecutionError::other(format!(
					"shell approval timed out after {timeout_secs}s; command was not executed"
				)));
			}
		};
		if resolution.decision == ApprovalDecision::Denied {
			return Err(ToolExecutionError::permission_denied(format!(
				"shell command denied{}",
				resolution
					.reason
					.map(|reason| format!(": {reason}"))
					.unwrap_or_default()
			)));
		}
	}
	note_recent_command(&args.command);

	// A shell is an arbitrary mutation capability, so every approved invocation marks this
	// task's independent build-verification baseline stale.
	active_verify_tracker().record_untracked_mutation();
	let output = run_process(&args.command, &cwd, timeout).await?;
	Ok(render_output(&args.command, &cwd, timeout_secs, &output))
}

/// What a run ended with and printed, each stream under its heading.
fn streams(output: &ProcessOutput) -> String {
	let mut rendered = String::new();
	if !output.stdout.is_empty() {
		rendered.push_str(&format!("\nstdout:\n{}", output.stdout));
	}
	if !output.stderr.is_empty() {
		rendered.push_str(&format!("\nstderr:\n{}", output.stderr));
	}
	if output.truncated {
		rendered.push_str("\n[output capped at 32 KiB per stream]");
	}
	rendered
}

/// One run in the words every shell result uses.
fn render_output(
	command: &str,
	cwd: &Path,
	timeout_secs: u64,
	output: &ProcessOutput,
) -> String {
	let cwd_display = display_relative(cwd);
	format!(
		"shell: {} (cwd: {cwd_display}, timeout: {timeout_secs}s) -> {}{}",
		sanitize(command.as_bytes(), 512).0.replace('\n', " "),
		status_words(output.status),
		streams(output)
	)
}

/// The same run as a prompt line and what came out of it, for the model.
fn render_for_model(command: &str, output: &ProcessOutput) -> String {
	format!(
		"$ {}\n{}{}",
		command.trim_end(),
		status_words(output.status),
		streams(output)
	)
}

struct ProcessOutput {
	status: std::process::ExitStatus,
	stdout: String,
	stderr: String,
	truncated: bool,
}

/// How a command ended, in the same words on every platform: Windows says "exit code" otherwise.
fn status_words(status: std::process::ExitStatus) -> String {
	#[cfg(not(windows))]
	{
		status.to_string()
	}
	#[cfg(windows)]
	{
		status
			.code()
			.map_or_else(|| status.to_string(), |code| format!("exit status: {code}"))
	}
}

async fn read_bounded<R>(mut reader: R) -> Result<(Vec<u8>, bool), std::io::Error>
where
	R: tokio::io::AsyncRead + Unpin,
{
	let mut kept = Vec::new();
	let mut truncated = false;
	let mut chunk = [0_u8; 8192];
	loop {
		let read = reader.read(&mut chunk).await?;
		if read == 0 {
			return Ok((kept, truncated));
		}
		let remaining = STREAM_CAP.saturating_sub(kept.len());
		kept.extend_from_slice(&chunk[..read.min(remaining)]);
		truncated |= read > remaining;
		// Keep draining after the cap so a verbose child never blocks on a full pipe.
	}
}

async fn run_process(
	command: &str,
	cwd: &Path,
	timeout: Duration,
) -> Result<ProcessOutput, ToolExecutionError> {
	#[cfg(unix)]
	let mut process = {
		let mut command_builder = Command::new("/bin/sh");
		command_builder.arg("-c");
		command_builder
	};
	#[cfg(windows)]
	let mut process = {
		let mut command_builder = Command::new("cmd");
		command_builder.arg("/C");
		command_builder
	};
	process
		.arg(command)
		.current_dir(cwd)
		.stdin(Stdio::null())
		.stdout(Stdio::piped())
		.stderr(Stdio::piped())
		.kill_on_drop(true);
	// The command runs with the user's privileges, and whatever it starts — a build script, a
	// test, a tool of its own — reads the shell's environment, so the shell is not told this
	// run's keys: it inherits only what [`refinery_base::keys::child_environment`] keeps.
	process.env_clear();
	process.envs(refinery_base::keys::child_environment());
	isolate(&mut process);
	let mut child = process.spawn().map_err(|error| {
		ToolExecutionError::other(format!("failed to spawn shell: {error}"))
	})?;
	let stdout = child
		.stdout
		.take()
		.ok_or_else(|| ToolExecutionError::other("stdout pipe missing"))?;
	let stderr = child
		.stderr
		.take()
		.ok_or_else(|| ToolExecutionError::other("stderr pipe missing"))?;
	let mut guard = ProcessTree::new(&child);

	let execution = async {
		let (status, stdout, stderr) =
			tokio::join!(child.wait(), read_bounded(stdout), read_bounded(stderr));
		let status = status.map_err(|error| {
			ToolExecutionError::other(format!("shell wait failed: {error}"))
		})?;
		let (stdout, stdout_capped) = stdout.map_err(|error| {
			ToolExecutionError::other(format!("stdout read failed: {error}"))
		})?;
		let (stderr, stderr_capped) = stderr.map_err(|error| {
			ToolExecutionError::other(format!("stderr read failed: {error}"))
		})?;
		Ok::<_, ToolExecutionError>((status, stdout, stderr, stdout_capped || stderr_capped))
	};
	let (status, stdout, stderr, truncated) =
		match tokio::time::timeout(timeout, execution).await {
			Ok(result) => {
				guard.disarm();
				result?
			}
			Err(_) => {
				return Err(ToolExecutionError::other(format!(
					"shell timed out after {}s and was terminated",
					timeout.as_secs()
				)));
			}
		};
	let (stdout, stdout_capped) = sanitize(&stdout, STREAM_CAP);
	let (stderr, stderr_capped) = sanitize(&stderr, STREAM_CAP);
	Ok(ProcessOutput {
		status,
		stdout,
		stderr,
		truncated: truncated || stdout_capped || stderr_capped,
	})
}

fn sanitize(bytes: &[u8], cap: usize) -> (String, bool) {
	let text = String::from_utf8_lossy(bytes);
	let mut chars = text.chars();
	let mut output = String::new();
	let mut truncated = false;
	while let Some(ch) = chars.next() {
		if ch == '\u{1b}' {
			match chars.next() {
				Some('[') => {
					for next in chars.by_ref() {
						if ('@'..='~').contains(&next) {
							break;
						}
					}
				}
				Some(']') => {
					for next in chars.by_ref() {
						if next == '\u{7}' {
							break;
						}
					}
				}
				_ => {}
			}
			continue;
		}
		if ch.is_control() && !matches!(ch, '\n' | '\t') {
			continue;
		}
		if output.len() + ch.len_utf8() > cap {
			truncated = true;
			break;
		}
		output.push(ch);
	}
	(output, truncated)
}

#[cfg(test)]
mod tests;
