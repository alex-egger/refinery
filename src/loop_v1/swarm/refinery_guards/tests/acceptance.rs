//! Per-task acceptance gate tests.

use std::{fs, path::Path, sync::Arc, sync::Mutex};

use crate::loop_v1::swarm::{
	refinery_guards::{
		acceptance_gate,
		test_support::{candidate, head_sha, recording_verifier},
	},
	worktree::tests::init_temp_git_repo,
};

#[tokio::test]
async fn acceptance_gate_requires_every_candidate_filter_to_pass() {
	let calls = Arc::new(Mutex::new(Vec::new()));
	let verifier = recording_verifier(Arc::clone(&calls), None);
	let crate_root = Path::new("/virtual/refinery-crate");
	let candidates = vec![
		candidate("loop/task-a", Some("cargo test --lib a")),
		candidate("loop/task-b", Some("  cargo test --lib b  ")),
		candidate("loop/task-c", Some("cargo test --lib c")),
	];
	let mut failed_branches = Vec::new();

	let outcome = acceptance_gate(
		&candidates,
		crate_root,
		&verifier,
		&mut failed_branches,
		"verified-sha-123".to_string(),
	)
	.await;

	assert!(outcome.is_none(), "all filters passed: {outcome:?}");
	assert!(failed_branches.is_empty());
	// Every candidate's own (trimmed) filter must be enforced with `Some(filter)`.
	assert_eq!(
		*calls.lock().expect("verify call log lock"),
		vec![
			(
				crate_root.to_path_buf(),
				Some("cargo test --lib a".to_string())
			),
			(
				crate_root.to_path_buf(),
				Some("cargo test --lib b".to_string())
			),
			(
				crate_root.to_path_buf(),
				Some("cargo test --lib c".to_string())
			),
		]
	);
}

#[tokio::test]
async fn acceptance_gate_filter_failure_returns_unlanded_outcome_without_fast_forward() {
	let (repo_root, crate_dir) = init_temp_git_repo(None);
	let initial_head = head_sha(&crate_dir);
	let calls = Arc::new(Mutex::new(Vec::new()));
	let verifier = recording_verifier(Arc::clone(&calls), Some("reject-b"));
	let candidates = vec![
		candidate("loop/task-a", Some("pass-a")),
		candidate("loop/task-b", Some("reject-b")),
		candidate("loop/task-c", Some("pass-c")),
	];
	let mut failed_branches = vec![(
		"loop/task-earlier".to_string(),
		"earlier merge conflict".to_string(),
	)];
	let verified_sha = "verified-sha-456";

	let outcome = acceptance_gate(
		&candidates,
		&crate_dir,
		&verifier,
		&mut failed_branches,
		verified_sha.to_string(),
	)
	.await
	.expect("a failed filter must produce an outcome");

	assert!(outcome.merged_branches.is_empty());
	assert_eq!(outcome.merged_commit, None);
	assert!(!outcome.fast_forwarded_host);
	assert_eq!(
		outcome.failed_branches,
		vec![
			(
				"loop/task-earlier".to_string(),
				"earlier merge conflict".to_string()
			),
			(
				"loop/task-b".to_string(),
				"acceptance filter `Some(\"reject-b\")` failed".to_string()
			),
		]
	);
	assert_eq!(failed_branches, outcome.failed_branches);
	assert!(
		outcome.summary.contains("loop/task-b"),
		"{}",
		outcome.summary
	);
	assert!(
		outcome.summary.contains(verified_sha),
		"{}",
		outcome.summary
	);
	assert!(
		outcome.summary.contains("not fast-forwarded"),
		"{}",
		outcome.summary
	);

	// The gate short-circuits on rejection, and no caller-side fast-forward happens.
	assert_eq!(
		*calls.lock().expect("verify call log lock"),
		vec![
			(crate_dir.clone(), Some("pass-a".to_string())),
			(crate_dir.clone(), Some("reject-b".to_string())),
		]
	);
	assert_eq!(head_sha(&crate_dir), initial_head);

	let _ = fs::remove_dir_all(&repo_root);
}
