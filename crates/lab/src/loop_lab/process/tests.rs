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
