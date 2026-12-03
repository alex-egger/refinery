use super::*;
use crate::loop_v1::paths::CanonicalizeExt;

#[tokio::test]
async fn acceptance_filters_run_against_refinery_worktree_not_host() {
	let (repo_root, crate_dir) = init_temp_git_repo(Some("crates/alpha"));
	let wt = create_task_worktree(&crate_dir, "accept").expect("candidate worktree");
	fs::write(
		wt.worktree_crate_root.join("accepted.rs"),
		"pub const OK: bool = true;\n",
	)
	.expect("write candidate change");
	commit_worktree_changes(&wt, "task accept").expect("commit candidate");
	let branch = wt.branch.clone();
	let branch_sha = run_git(&repo_root, &["rev-parse", &branch]).expect("candidate commit");
	let candidate = RefineryCandidate {
		label: "accept".to_string(),
		branch: branch.clone(),
		worktree_git_root: Some(wt.worktree_git_root),
		acceptance_filter: Some("accept-filter".to_string()),
	};
	let layout = resolve_repo_layout(&crate_dir).expect("repo layout");
	let expected_root = layout.worktrees_base.join("_refinery").join("crates/alpha");
	let host_root = crate_dir.canonicalize_plain().expect("host crate root");
	let calls = Arc::new(Mutex::new(Vec::new()));
	let verifier =
		recording_acceptance_verifier(Arc::clone(&calls), crate_dir.join("accepted.rs"));

	let outcome = run_refinery_with_verifier(&crate_dir, &[candidate], true, &verifier)
		.await
		.expect("refinery run");
	assert!(outcome.fast_forwarded_host);
	let calls = calls.lock().expect("call log lock");
	let expected_root = expected_root
		.canonicalize_plain()
		.expect("refinery crate root exists");
	assert!(calls.iter().any(|(_, filter, _, _)| filter.is_none()));
	assert!(
		calls
			.iter()
			.any(|(_, filter, _, _)| filter.as_deref() == Some("accept-filter")),
		"acceptance filter was never invoked"
	);
	for (root, filter, integrated, host_dirty_during_verify) in calls.iter() {
		assert_eq!(
			root, &expected_root,
			"verification ran outside the refinery worktree ({filter:?})"
		);
		assert_ne!(
			root, &host_root,
			"acceptance must never target the host crate"
		);
		assert!(
			*integrated,
			"integrated change must be visible to {filter:?}"
		);
		assert!(
			!*host_dirty_during_verify,
			"host changed before fast-forward"
		);
	}
	assert_eq!(
		run_git(&repo_root, &["rev-parse", &branch]).expect("candidate branch survived"),
		branch_sha
	);
	assert!(crate_dir.join("accepted.rs").is_file());
	let _ = fs::remove_dir_all(&repo_root);
}
