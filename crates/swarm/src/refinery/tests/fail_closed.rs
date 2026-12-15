use super::*;

#[tokio::test]
async fn dirty_host_preflight_refuses_before_any_mutation() {
	let (repo_root, crate_dir) = init_temp_git_repo(Some("crates/alpha"));
	let (candidate, candidate_sha) =
		candidate_with_file(&repo_root, &crate_dir, "dirty", "candidate.rs");
	let branch = candidate.branch.clone();
	fs::write(crate_dir.join("lib.rs"), "dirty tracked\n").expect("dirty tracked file");
	fs::write(crate_dir.join("untracked.txt"), "untracked\n").expect("untracked file");
	let layout = resolve_repo_layout(&crate_dir).expect("repo layout");
	let head_before = head_commit_sha(&repo_root).expect("head before");
	let status_before = host_tree_status(&repo_root).expect("status before");
	let exclude_path = repo_root.join(".git/info/exclude");
	let exclude_before = fs::read_to_string(&exclude_path).unwrap_or_default();
	let stash_before = run_git(&repo_root, &["stash", "list"]).expect("stash list before");
	let worktrees_before = list_managed_worktrees(&crate_dir).expect("worktrees before");

	let error = run_refinery_with_verifier(&crate_dir, &[candidate], true, &never_verifier)
		.await
		.expect_err("dirty host must be refused");
	assert!(
		error.to_string().contains("dirty host working tree"),
		"{error}"
	);
	assert!(error.to_string().contains("lib.rs"), "{error}");
	assert!(error.to_string().contains("untracked.txt"), "{error}");
	assert!(error.to_string().contains("git status --short"), "{error}");

	assert_eq!(
		head_commit_sha(&repo_root).expect("head after"),
		head_before
	);
	assert_eq!(
		host_tree_status(&repo_root).expect("status after"),
		status_before
	);
	assert_eq!(
		fs::read_to_string(crate_dir.join("lib.rs")).expect("dirty content intact"),
		"dirty tracked\n"
	);
	assert!(crate_dir.join("untracked.txt").is_file());
	assert_eq!(
		run_git(&repo_root, &["stash", "list"]).expect("stash list after"),
		stash_before
	);
	assert_eq!(
		fs::read_to_string(&exclude_path).unwrap_or_default(),
		exclude_before,
		"preflight must not touch git excludes"
	);
	assert!(
		!layout.worktrees_base.join("_refinery").exists(),
		"preflight must not create a refinery worktree"
	);
	assert_eq!(
		run_git(&repo_root, &["rev-parse", &branch]).expect("candidate branch survived"),
		candidate_sha
	);
	let worktrees_after = list_managed_worktrees(&crate_dir).expect("worktrees after");
	assert_eq!(worktrees_after.len(), worktrees_before.len());
	assert!(worktrees_after.iter().any(|wt| wt.branch == branch));
	let _ = fs::remove_dir_all(&repo_root);
}
