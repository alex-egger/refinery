use super::*;
use serde_json::Value;
use std::{fs, path::PathBuf, process::Command, sync::atomic::AtomicUsize};

static TEST_REPO_SEQ: AtomicUsize = AtomicUsize::new(1);

fn temp_repo() -> PathBuf {
	let seq = TEST_REPO_SEQ.fetch_add(1, Ordering::Relaxed);
	let dir = std::env::temp_dir()
		.join(format!("loop_host_patch_test_{}_{seq}", std::process::id()));
	let _ = fs::remove_dir_all(&dir);
	fs::create_dir_all(&dir).unwrap();
	let status = Command::new("git")
		.args(["init", "-b", "main"])
		.current_dir(&dir)
		.status()
		.unwrap();
	assert!(status.success());
	dir
}

#[test]
fn host_patch_schema_is_constrained_to_message_and_optional_note() {
	let definition = rig::tool::tool_definition(&CommitHostPatch).parameters;
	let Value::Object(root) = definition else {
		panic!("tool definition must be a JSON object");
	};
	let Value::Array(required) = root.get("required").expect("required list") else {
		panic!("required must be a list");
	};
	assert_eq!(required, &vec![Value::String("message".to_string())]);
	let Value::Object(properties) = root.get("properties").expect("properties") else {
		panic!("properties must be an object");
	};
	let mut names: Vec<&String> = properties.keys().collect();
	names.sort();
	assert_eq!(names, vec!["message", "note"]);
	assert_eq!(root.get("additionalProperties"), Some(&Value::Bool(false)));
}

#[test]
fn host_patch_lease_refuses_concurrent_host_writers() {
	let dir = temp_repo();
	let first = acquire_landing_lease(&dir).expect("first lease");
	let conflict = acquire_landing_lease(&dir).expect_err("second writer must be refused");
	assert!(
		conflict.to_string().contains("host write lease conflict"),
		"{conflict}"
	);
	drop(first);
	let third = acquire_landing_lease(&dir).expect("lease available after release");
	drop(third);
	let _ = fs::remove_dir_all(&dir);
}
