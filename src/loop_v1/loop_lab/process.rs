//! Bounded, shell-free subprocess execution with process-group cleanup.

use std::{
	ffi::OsString,
	io::{Read, Write},
	path::Path,
	process::{Child, Command, ExitStatus, Stdio},
	thread,
	time::{Duration, Instant},
};

#[cfg(unix)]
use std::os::unix::process::CommandExt;

pub(crate) const MAX_LOG_BYTES: usize = 512 * 1024;

#[derive(Debug)]
pub(crate) struct ProcessRequest<'a> {
	pub program: &'a Path,
	pub args: &'a [String],
	pub cwd: &'a Path,
	pub stdin: Option<Vec<u8>>,
	pub env: Vec<(OsString, OsString)>,
	pub timeout: Duration,
	pub output_limit: usize,
}

#[derive(Debug)]
pub(crate) struct ProcessOutput {
	pub status: Option<ExitStatus>,
	pub stdout: String,
	pub stderr: String,
	pub stdout_truncated: bool,
	pub stderr_truncated: bool,
	pub timed_out: bool,
	#[allow(dead_code)]
	pub duration_ms: u64,
}

impl ProcessOutput {
	pub fn exit_code(&self) -> Option<i32> {
		self.status.and_then(|status| status.code())
	}

	pub fn succeeded(&self) -> bool {
		!self.timed_out && self.status.is_some_and(|status| status.success())
	}
}

struct GroupGuard {
	#[cfg(unix)]
	id: Option<u32>,
}

impl GroupGuard {
	fn new(id: Option<u32>) -> Self {
		Self {
			#[cfg(unix)]
			id,
		}
	}
}

impl Drop for GroupGuard {
	fn drop(&mut self) {
		#[cfg(unix)]
		if let Some(id) = self.id.filter(|id| *id > 1) {
			// The lab child owns a fresh process group. Kill any descendants that inherited its
			// stdout/stderr handles, both after normal exit and after timeout.
			let _ = Command::new("kill")
				.args(["-KILL", "--", &format!("-{id}")])
				.stdin(Stdio::null())
				.stdout(Stdio::null())
				.stderr(Stdio::null())
				.status();
		}
	}
}

fn read_bounded<R: Read>(mut reader: R, output_limit: usize) -> (String, bool) {
	let mut bytes = Vec::new();
	let mut truncated = false;
	let mut buffer = vec![0_u8; 8192.min(output_limit)];
	loop {
		match reader.read(&mut buffer) {
			Ok(0) => break,
			Ok(count) => {
				let remaining = output_limit.saturating_sub(bytes.len());
				bytes.extend_from_slice(&buffer[..count.min(remaining)]);
				if count > remaining {
					truncated = true;
				}
			}
			Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
			Err(_) => {
				truncated = true;
				break;
			}
		}
	}
	(String::from_utf8_lossy(&bytes).into_owned(), truncated)
}

fn terminate(child: &mut Child) {
	#[cfg(not(unix))]
	let _ = child.kill();
	// On Unix GroupGuard terminates the whole process group. Calling kill here as well covers a
	// failed process-group setup without changing the recorded exit status.
	#[cfg(unix)]
	let _ = child.kill();
}

pub(crate) fn run_process(request: ProcessRequest<'_>) -> Result<ProcessOutput, String> {
	let start = Instant::now();
	let timeout = request.timeout;
	let output_limit = request.output_limit.clamp(1, MAX_LOG_BYTES);
	let has_stdin = request.stdin.is_some();
	let mut command = Command::new(request.program);
	command
		.args(request.args)
		.current_dir(request.cwd)
		.stdin(if has_stdin {
			Stdio::piped()
		} else {
			Stdio::null()
		})
		.stdout(Stdio::piped())
		.stderr(Stdio::piped())
		.envs(request.env);
	#[cfg(unix)]
	command.process_group(0);

	let mut child = command.spawn().map_err(|error| {
		format!("failed to spawn `{}`: {error}", request.program.display())
	})?;
	let group = GroupGuard::new(Some(child.id()));

	// Take stdin immediately and hand it to an owned writer thread. Writing inline here would
	// block the deadline loop forever when the child does not drain a request bigger than the
	// pipe buffer.
	let stdin_thread = match request.stdin {
		Some(input) => child
			.stdin
			.take()
			.map(|mut pipe| thread::spawn(move || pipe.write_all(&input))),
		None => {
			drop(child.stdin.take());
			None
		}
	};
	let stdout_thread = child
		.stdout
		.take()
		.map(|pipe| thread::spawn(move || read_bounded(pipe, output_limit)));
	let stderr_thread = child
		.stderr
		.take()
		.map(|pipe| thread::spawn(move || read_bounded(pipe, output_limit)));

	let mut error = if has_stdin && stdin_thread.is_none() {
		Some("child stdin was requested but unavailable".to_string())
	} else if stdout_thread.is_none() {
		Some("child stdout was unavailable".to_string())
	} else if stderr_thread.is_none() {
		Some("child stderr was unavailable".to_string())
	} else {
		None
	};

	let mut timed_out = false;
	let mut status = None;
	if error.is_none() {
		loop {
			match child.try_wait() {
				Ok(Some(observed)) => {
					status = Some(observed);
					break;
				}
				Ok(None) if start.elapsed() >= timeout => {
					timed_out = true;
					break;
				}
				Ok(None) => thread::sleep(Duration::from_millis(20)),
				Err(wait_error) => {
					error = Some(format!(
						"failed while waiting for child process: {wait_error}"
					));
					break;
				}
			}
		}
	}

	// Single post-spawn cleanup path: kill the child/group when the run did not end cleanly,
	// always try to reap the child, then drop the group so descendant-held pipes close before
	// joining the readers and the writer.
	if timed_out || error.is_some() {
		terminate(&mut child);
	}
	if let Ok(waited) = child.wait() {
		status = Some(waited);
	}
	drop(group);

	let mut stdout = String::new();
	let mut stdout_truncated = false;
	if let Some(handle) = stdout_thread {
		match handle.join() {
			Ok((text, truncated)) => {
				stdout = text;
				stdout_truncated = truncated;
			}
			Err(_) => {
				if error.is_none() {
					error = Some("stdout reader panicked".to_string());
				}
			}
		}
	}
	let mut stderr = String::new();
	let mut stderr_truncated = false;
	if let Some(handle) = stderr_thread {
		match handle.join() {
			Ok((text, truncated)) => {
				stderr = text;
				stderr_truncated = truncated;
			}
			Err(_) => {
				if error.is_none() {
					error = Some("stderr reader panicked".to_string());
				}
			}
		}
	}
	if let Some(handle) = stdin_thread {
		match handle.join() {
			Ok(Ok(())) => {}
			Ok(Err(write_error)) => {
				// A killed child closes the pipe on timeout; that broken pipe is expected and must
				// not replace the timed_out result. Non-timeout failures surface after cleanup.
				if !timed_out && error.is_none() {
					error = Some(format!("failed to write child stdin: {write_error}"));
				}
			}
			Err(_) => {
				if error.is_none() {
					error = Some("stdin writer panicked".to_string());
				}
			}
		}
	}

	if let Some(error) = error {
		return Err(error);
	}

	Ok(ProcessOutput {
		status,
		stdout,
		stderr,
		stdout_truncated,
		stderr_truncated,
		timed_out,
		duration_ms: start.elapsed().as_millis().min(u64::MAX as u128) as u64,
	})
}

pub(crate) fn args(values: &[&str]) -> Vec<String> {
	values.iter().map(|value| (*value).to_string()).collect()
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	#[cfg(unix)]
	fn captures_output_without_a_shell() {
		let output = run_process(ProcessRequest {
			program: Path::new("/bin/sh"),
			args: &args(&["-c", "printf stdout; printf stderr >&2"]),
			cwd: Path::new("."),
			stdin: None,
			env: vec![],
			timeout: Duration::from_secs(5),
			output_limit: 4096,
		})
		.unwrap();
		assert!(output.succeeded());
		assert_eq!(output.stdout, "stdout");
		assert_eq!(output.stderr, "stderr");
	}

	#[test]
	#[cfg(unix)]
	fn timeout_returns_observed_status() {
		let output = run_process(ProcessRequest {
			program: Path::new("/bin/sh"),
			args: &args(&["-c", "sleep 30"]),
			cwd: Path::new("."),
			stdin: None,
			env: vec![],
			timeout: Duration::from_millis(50),
			output_limit: 4096,
		})
		.unwrap();
		assert!(output.timed_out);
		assert!(!output.succeeded());
	}

	#[test]
	#[cfg(unix)]
	fn output_limit_is_honoured_and_reported() {
		let output = run_process(ProcessRequest {
			program: Path::new("/bin/sh"),
			args: &args(&["-c", "printf 0123456789"]),
			cwd: Path::new("."),
			stdin: None,
			env: vec![],
			timeout: Duration::from_secs(5),
			output_limit: 4,
		})
		.unwrap();
		assert_eq!(output.stdout, "0123");
		assert!(output.stdout_truncated);
	}

	#[test]
	#[cfg(unix)]
	fn undrained_stdin_does_not_stall_timeout() {
		let started = Instant::now();
		let output = run_process(ProcessRequest {
			program: Path::new("/bin/sh"),
			args: &args(&["-c", "sleep 30; cat >/dev/null"]),
			cwd: Path::new("."),
			stdin: Some(vec![b'x'; 1024 * 1024]),
			env: vec![],
			timeout: Duration::from_millis(50),
			output_limit: 4096,
		})
		.unwrap();
		assert!(output.timed_out);
		assert!(!output.succeeded());
		assert!(
			started.elapsed() < Duration::from_secs(3),
			"run_process stalled on undrained stdin: {:?}",
			started.elapsed()
		);
	}

	/// The same runner through `cmd.exe`, for the platform that has no `/bin/sh`.
	#[test]
	#[cfg(windows)]
	fn captures_output_through_cmd() {
		let output = run_process(ProcessRequest {
			program: Path::new("cmd.exe"),
			args: &args(&["/C", "echo stdout"]),
			cwd: Path::new("."),
			stdin: None,
			env: vec![],
			timeout: Duration::from_secs(10),
			output_limit: 4096,
		})
		.unwrap();
		assert!(output.succeeded(), "{output:?}");
		assert_eq!(output.stdout.trim(), "stdout");
		assert_eq!(output.stderr, "");
	}
}
