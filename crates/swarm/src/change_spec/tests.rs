//! The contract as it is parsed and compiled: what a spec says is what the dispatch asks for,
//! and nothing it cannot enforce is accepted.

use serde_json::Value;

use super::{ChangeSpec, compile_change_spec, parse_change_spec};

const MINIMAL: &str = r#"
schema_version = 1
title = "Repair parser"
goal = "Upgrade the parser and repair all breaking call sites"
allowed_paths = ["src/parser", "tests/parser"]
allow_host_commit = false
max_turns = 120
[acceptance]
test_filter = "parser::tests"
"#;

fn parsed_spec() -> ChangeSpec {
	parse_change_spec(MINIMAL).expect("minimal spec")
}
fn payload(spec: &ChangeSpec) -> Value {
	compile_change_spec(spec, false).expect("compile")
}
#[test]
fn compiles_manual_landing_and_typed_acceptance() {
	let payload = payload(&parsed_spec());
	let task = &payload["tasks"][0];
	assert_eq!(payload["action"], "create");
	assert_eq!(payload["dispatch"], false);
	assert_eq!(task["role"], "polecat");
	assert_eq!(task["contract"]["manual_landing"], true);
	assert_eq!(task["acceptance_filter"], "parser::tests");
	assert_eq!(task["autonomy"]["may_delegate"], false);
	assert_eq!(task["max_turns"], 120);
	assert!(
		task["prompt"]
			.as_str()
			.unwrap()
			.contains("manual_landing=true")
	);
}

#[test]
fn explicit_auto_landing_maps_to_runtime_contract() {
	let mut spec = parsed_spec();
	spec.allow_host_commit = true;
	let payload = payload(&spec);
	assert_eq!(payload["tasks"][0]["contract"]["manual_landing"], false);
}

#[test]
fn rejects_unsafe_or_unenforced_spec_controls() {
	for path in [
		"/tmp/repo",
		".",
		"../outside",
		"src//../outside",
		"src\\parser",
		".env.toml",
		".git/config",
		"config.json",
		"src/*",
	] {
		let raw = MINIMAL.replace("src/parser\", \"tests/parser", path);
		assert!(
			parse_change_spec(&raw).is_err(),
			"accepted unsafe path {path:?}"
		);
	}
	assert!(
		parse_change_spec(&MINIMAL.replace("allow_host_commit = false", "max_cost_usd = 3.0"))
			.is_err()
	);
	assert!(
		parse_change_spec(&MINIMAL.replace("schema_version = 1", "schema_version = 2"))
			.is_err()
	);
	assert!(parse_change_spec(&MINIMAL.replace("max_turns = 120", "max_turns = 0")).is_err());
}
