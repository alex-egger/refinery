use std::{
	path::Path,
	process::{Command, Output},
};

use serde_json::Value;

fn run(args: &[&str]) -> Output {
	Command::new(env!("CARGO_BIN_EXE_loop-engineering"))
		.args(args)
		.current_dir(env!("CARGO_MANIFEST_DIR"))
		.output()
		.expect("run ProofPatch CLI")
}

fn stdout_json(output: &Output) -> Value {
	serde_json::from_slice(&output.stdout).unwrap_or_else(|error| {
		panic!(
			"stdout must be one JSON value: {error}; stdout={}; stderr={}",
			String::from_utf8_lossy(&output.stdout),
			String::from_utf8_lossy(&output.stderr)
		)
	})
}

#[test]
fn compile_is_credential_free_json_and_defaults_to_manual_landing() {
	let output = run(&[
		"proofpatch",
		"compile",
		"benchmarks/proofpatch/minimal.toml",
	]);
	assert!(
		output.status.success(),
		"{}",
		String::from_utf8_lossy(&output.stderr)
	);
	let value = stdout_json(&output);
	assert_eq!(value["action"], "create");
	assert_eq!(value["dispatch"], false);
	assert_eq!(value["tasks"][0]["contract"]["manual_landing"], true);
	assert_eq!(value["tasks"][0]["acceptance_filter"], "parser::tests");
}

#[test]
fn committed_contract_suite_passes_through_the_real_binary() {
	let output = run(&["proofpatch", "bench", "benchmarks/proofpatch/suite.toml"]);
	assert!(
		output.status.success(),
		"{}",
		String::from_utf8_lossy(&output.stderr)
	);
	let value = stdout_json(&output);
	assert_eq!(value["suite"], "proofpatch-contract-v1");
	assert_eq!(value["total"], 5);
	assert_eq!(value["failed_cases"], 0);
	assert_eq!(value["executor"], "contract_v1");
}

#[test]
fn invalid_spec_is_a_structured_error_without_stdout() {
	let output = run(&[
		"proofpatch",
		"compile",
		"benchmarks/proofpatch/invalid.toml",
	]);
	assert!(!output.status.success());
	assert!(output.stdout.is_empty());
	let error: Value = serde_json::from_slice(&output.stderr).expect("JSON stderr");
	assert!(error["error"].as_str().unwrap().contains("max_cost_usd"));
}

#[test]
fn help_does_not_touch_the_working_tree() {
	let output = run(&["proofpatch", "--help"]);
	assert!(output.status.success());
	let value = stdout_json(&output);
	assert!(
		value["usage"]
			.as_array()
			.unwrap()
			.iter()
			.any(|usage| usage == "proofpatch compile SPEC.toml")
	);
	assert!(Path::new("benchmarks/proofpatch/minimal.toml").is_file());
}
