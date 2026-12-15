use super::*;

#[test]
fn prepare_refinery_worktree_refuses_dirty_existing_worktree() {
	let (repo_root, crate_dir) = init_temp_git_repo(None);
	let layout = resolve_repo_layout(&crate_dir).expect("repo layout");
	let target = head_commit_sha(&repo_root).expect("target sha");
	let (refinery_root, _) =
		prepare_refinery_worktree(&layout, &target).expect("prepare refinery worktree");
	let sentinel = refinery_root.join("dirty.txt");
	fs::write(&sentinel, "keep me").expect("dirty refinery worktree");

	let err = prepare_refinery_worktree(&layout, &target)
		.expect_err("dirty refinery worktree must be preserved");
	assert!(
		err.to_string()
			.contains("refusing to reset dirty refinery worktree"),
		"{err}"
	);
	assert_eq!(fs::read_to_string(&sentinel).unwrap(), "keep me");
	assert_eq!(head_commit_sha(&refinery_root).unwrap(), target);
	assert!(
		run_git(
			&refinery_root,
			&["symbolic-ref", "--quiet", "--short", "HEAD"]
		)
		.expect("refinery branch")
			== "loop/refinery"
	);
	let _ = fs::remove_dir_all(&repo_root);
}

#[test]
fn prepare_refinery_worktree_refuses_unexpected_directory() {
	let (repo_root, crate_dir) = init_temp_git_repo(None);
	let layout = resolve_repo_layout(&crate_dir).expect("repo layout");
	let target = head_commit_sha(&repo_root).expect("target sha");
	let unexpected = layout.worktrees_base.join("_refinery");
	fs::create_dir_all(&unexpected).expect("seed unexpected directory");
	let sentinel = unexpected.join("precious.txt");
	fs::write(&sentinel, "do not delete").expect("write sentinel");

	let err = prepare_refinery_worktree(&layout, &target)
		.expect_err("unexpected directory must be preserved");
	assert!(
		err.to_string()
			.contains("refusing to remove unexpected directory"),
		"{err}"
	);
	assert_eq!(fs::read_to_string(&sentinel).unwrap(), "do not delete");
	assert!(list_managed_worktrees(&crate_dir).unwrap().is_empty());
	let _ = fs::remove_dir_all(&repo_root);
}

#[test]
fn prepare_refinery_worktree_reuses_clean_worktree_for_a_new_target() {
	let (repo_root, crate_dir) = init_temp_git_repo(None);
	let layout = resolve_repo_layout(&crate_dir).expect("repo layout");
	let first = head_commit_sha(&repo_root).expect("first target");
	let (refinery_root, _) =
		prepare_refinery_worktree(&layout, &first).expect("first refinery preparation");

	fs::write(
		repo_root.join("second.rs"),
		"pub const SECOND: bool = true;\n",
	)
	.expect("write host change");
	run_git(&repo_root, &["add", "-A"]).expect("stage host change");
	run_git(
		&repo_root,
		&[
			"-c",
			"user.name=test",
			"-c",
			"user.email=test@example.com",
			"commit",
			"--no-gpg-sign",
			"-m",
			"second",
		],
	)
	.expect("commit host change");
	let second = head_commit_sha(&repo_root).expect("second target");

	let (refinery_again, _) =
		prepare_refinery_worktree(&layout, &second).expect("second refinery preparation");
	assert_eq!(refinery_again, refinery_root);
	assert_eq!(head_commit_sha(&refinery_root).unwrap(), second);
	assert!(refinery_root.join("second.rs").is_file());
	assert!(
		run_git(&refinery_root, &["status", "--porcelain"])
			.expect("clean refinery status")
			.is_empty()
	);
	let _ = fs::remove_dir_all(&repo_root);
}
