use serde_json::Value;
use std::{
	fs,
	io::Write,
	path::{Path, PathBuf},
	process::{Command, Stdio},
};

fn run(args: &[&str]) -> std::process::Output {
	Command::new(env!("CARGO_BIN_EXE_loop-engineering"))
		.args(args)
		.output()
		.expect("run Loop Lab CLI")
}

#[test]
fn lab_help_is_available_without_credentials() {
	let output = run(&["lab", "--help"]);
	assert!(
		output.status.success(),
		"{}",
		String::from_utf8_lossy(&output.stderr)
	);
	let value: Value = serde_json::from_slice(&output.stdout).unwrap();
	assert!(value["commands"].as_array().unwrap().iter().any(|usage| {
		usage
			.as_str()
			.is_some_and(|usage| usage.contains("lab run"))
	}));
	let help_alias = Command::new(env!("CARGO_BIN_EXE_loop-engineering"))
		.arg("help")
		.output()
		.unwrap();
	assert!(help_alias.status.success());
	assert!(
		String::from_utf8_lossy(&help_alias.stdout).contains("loop-engineering lab --help")
	);
	assert!(output.stdout.starts_with(b"{"));
}
#[test]
fn excessive_cost_cap_fails_before_agent_spawn() {
	let root =
		PathBuf::from("target").join(format!("lab-cli-preflight-{}", std::process::id()));
	let _ = fs::remove_dir_all(&root);
	fs::create_dir_all(&root).unwrap();
	let candidate = root.join("candidate.toml");
	fs::write(&candidate, "schema_version = 1\nname = \"too-expensive\"\nmodel = \"cheap\"\nmax_turns = 4\nmax_cost_usd = 1000.0\n").unwrap();
	let suite = Path::new(env!("CARGO_MANIFEST_DIR")).join("benchmarks/loop-lab/suite.toml");

	let output = Command::new(env!("CARGO_BIN_EXE_loop-engineering"))
		.arg("lab")
		.arg("run")
		.arg(&suite)
		.arg("--candidate")
		.arg(&candidate)
		.arg("--agent-program")
		.arg(root.join("missing-agent"))
		.arg("--output-dir")
		.arg(root.join("run"))
		.output()
		.unwrap();

	assert!(!output.status.success());
	let error = String::from_utf8(output.stderr).unwrap();
	assert!(error.contains("worst-case candidate spend"), "{error}");
	assert!(error.contains("suite cap"), "{error}");
	assert!(!root.join("run/trials").exists());
	let _ = fs::remove_dir_all(root);
}

#[test]
fn malformed_agent_request_is_a_json_error() {
	let mut child = Command::new(env!("CARGO_BIN_EXE_loop-engineering"))
		.arg("lab-agent")
		.stdin(Stdio::piped())
		.stdout(Stdio::piped())
		.stderr(Stdio::piped())
		.spawn()
		.unwrap();
	child.stdin.take().unwrap().write_all(b"{").unwrap();
	let output = child.wait_with_output().unwrap();
	assert!(!output.status.success());
	let error: Value = serde_json::from_slice(&output.stderr).unwrap();
	assert_eq!(output.status.code(), Some(2));
	assert_eq!(error["schema_version"], 1);
	assert!(
		error["error"]
			.as_str()
			.unwrap()
			.contains("invalid agent request")
	);
}
