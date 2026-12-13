use super::*;

#[test]
fn worktree_lifecycle_supports_nested_monorepo_crate_and_excludes() {
	let (repo_root, crate_dir) = init_temp_git_repo(Some("crates/alpha"));

	let wt = create_task_worktree(&crate_dir, "42").expect("create worktree");
	assert!(wt.branch.starts_with("loop/task-42-"));
	assert!(wt.worktree_crate_root.ends_with("crates/alpha"));
	assert!(wt.worktree_crate_root.join("lib.rs").is_file());

	// Host git status must remain completely clean thanks to `.git/info/exclude`.
	let host_status = run_git(&repo_root, &["status", "--porcelain"]).unwrap();
	assert!(
		host_status.is_empty(),
		"unexpected host status: {host_status}"
	);

	// Modify inside the isolated worktree without touching host `lib.rs`.
	fs::write(
		wt.worktree_crate_root.join("lib.rs"),
		"pub fn hello() -> usize { 42 }\n",
	)
	.unwrap();
	assert_eq!(
		fs::read_to_string(crate_dir.join("lib.rs")).unwrap(),
		"pub fn hello() -> usize { 1 }\n"
	);

	let outcome =
		commit_worktree_changes(&wt, "loop(task-42): return 42").expect("commit worktree");
	match outcome {
		WorktreeCommitOutcome::Committed {
			branch,
			changed_files,
			..
		} => {
			assert_eq!(branch, wt.branch);
			assert_eq!(changed_files, vec!["crates/alpha/lib.rs".to_string()]);
		}
		WorktreeCommitOutcome::NoChanges => panic!("expected Committed"),
	}

	let listed = list_managed_worktrees(&crate_dir).unwrap();
	assert_eq!(listed.len(), 1);
	assert!(listed[0].branch.starts_with("loop/task-42-"));

	// Non-destructive cleanup only removes branches that are already merged into the host.
	run_git(&repo_root, &["merge", "--ff-only", &wt.branch])
		.expect("merge task branch into host");

	remove_task_worktree(&crate_dir, &wt.worktree_git_root, Some(&wt.branch), true).unwrap();
	assert!(list_managed_worktrees(&crate_dir).unwrap().is_empty());
	assert!(
		run_git(
			&repo_root,
			&[
				"rev-parse",
				"--verify",
				&format!("refs/heads/{}", wt.branch)
			],
		)
		.is_err(),
		"merged task branch should be deleted"
	);

	let _ = fs::remove_dir_all(&repo_root);
}

#[test]
fn create_task_worktree_uses_launch_unique_names_for_each_call() {
	let (repo_root, crate_dir) = init_temp_git_repo(None);
	let launch_id = launch_instance_id();
	assert!(
		launch_id.contains(&std::process::id().to_string()),
		"launch id must identify this process: {launch_id}"
	);

	let first = create_task_worktree(&crate_dir, "42").expect("first worktree");
	let second = create_task_worktree(&crate_dir, "43").expect("second worktree");

	assert_eq!(first.branch, format!("loop/task-42-{launch_id}"));
	assert_eq!(second.branch, format!("loop/task-43-{launch_id}"));
	assert_ne!(first.branch, second.branch);
	assert_ne!(first.worktree_git_root, second.worktree_git_root);
	assert!(first.worktree_git_root.join(".git").exists());
	assert!(second.worktree_git_root.join(".git").exists());

	let listed = list_managed_worktrees(&crate_dir).expect("list worktrees");
	assert_eq!(listed.len(), 2);
	assert!(listed.iter().any(|wt| wt.branch == first.branch));
	assert!(listed.iter().any(|wt| wt.branch == second.branch));

	remove_task_worktree(
		&crate_dir,
		&first.worktree_git_root,
		Some(&first.branch),
		true,
	)
	.expect("remove first worktree");
	remove_task_worktree(
		&crate_dir,
		&second.worktree_git_root,
		Some(&second.branch),
		true,
	)
	.expect("remove second worktree");
	let _ = fs::remove_dir_all(&repo_root);
}

#[test]
fn create_task_worktree_refuses_existing_branch_without_resetting_it() {
	let (repo_root, crate_dir) = init_temp_git_repo(None);
	let layout = resolve_repo_layout(&crate_dir).expect("repo layout");
	let slug = "42";
	let launch_id = launch_instance_id();
	let branch = format!("loop/task-{slug}-{launch_id}");
	run_git(&repo_root, &["branch", &branch]).expect("seed existing worker branch");
	let head_before = head_commit_sha(&repo_root).expect("head before");
	let expected_path = layout
		.worktrees_base
		.join(format!("task-{slug}-{launch_id}"));

	let err = create_task_worktree(&crate_dir, slug).expect_err("must refuse existing branch");
	assert!(
		err.to_string()
			.contains("refusing to reset existing worker branch"),
		"{err}"
	);
	assert!(
		!expected_path.exists(),
		"failed create must not leave a worktree behind"
	);
	assert_eq!(head_commit_sha(&repo_root).unwrap(), head_before);
	assert_eq!(
		run_git(&repo_root, &["rev-parse", &branch]).unwrap(),
		head_before
	);
	assert!(list_managed_worktrees(&crate_dir).unwrap().is_empty());
	let _ = fs::remove_dir_all(&repo_root);
}

#[test]
fn create_task_worktree_refuses_existing_path_without_deleting_it() {
	let (repo_root, crate_dir) = init_temp_git_repo(None);
	let layout = resolve_repo_layout(&crate_dir).expect("repo layout");
	let slug = "42";
	let launch_id = launch_instance_id();
	let occupied = layout
		.worktrees_base
		.join(format!("task-{slug}-{launch_id}"));
	fs::create_dir_all(&occupied).expect("seed occupied worker path");
	let sentinel = occupied.join("precious.txt");
	fs::write(&sentinel, "do not delete").expect("write sentinel");
	let head_before = head_commit_sha(&repo_root).expect("head before");

	let err = create_task_worktree(&crate_dir, slug).expect_err("must refuse occupied path");
	assert!(
		err.to_string()
			.contains("refusing to remove existing worker path"),
		"{err}"
	);
	assert_eq!(fs::read_to_string(&sentinel).unwrap(), "do not delete");
	assert_eq!(head_commit_sha(&repo_root).unwrap(), head_before);
	let branch = format!("refs/heads/loop/task-{slug}-{launch_id}");
	assert!(run_git(&repo_root, &["rev-parse", "--verify", &branch]).is_err());
	let _ = fs::remove_dir_all(&repo_root);
}

#[test]
fn remove_task_worktree_preserves_dirty_worktree_and_reports_error() {
	let (repo_root, crate_dir) = init_temp_git_repo(None);
	let wt = create_task_worktree(&crate_dir, "dirty").expect("create worktree");
	let sentinel = wt.worktree_git_root.join("precious.txt");
	fs::write(&sentinel, "do not delete").expect("dirty the worktree");

	let err = remove_task_worktree(&crate_dir, &wt.worktree_git_root, Some(&wt.branch), true)
		.expect_err("dirty worktree must be preserved");
	assert!(
		err.to_string()
			.contains("refusing to remove dirty worktree"),
		"{err}"
	);
	assert_eq!(fs::read_to_string(&sentinel).unwrap(), "do not delete");
	assert!(wt.worktree_git_root.join(".git").exists());
	assert!(
		list_managed_worktrees(&crate_dir)
			.unwrap()
			.iter()
			.any(|entry| entry.branch == wt.branch),
		"dirty worktree must stay registered"
	);
	assert!(
		run_git(
			&repo_root,
			&[
				"rev-parse",
				"--verify",
				&format!("refs/heads/{}", wt.branch)
			],
		)
		.is_ok()
	);
	let _ = fs::remove_dir_all(&repo_root);
}

#[test]
fn remove_task_worktree_preserves_unmerged_branch_and_reports_error() {
	let (repo_root, crate_dir) = init_temp_git_repo(None);
	let wt = create_task_worktree(&crate_dir, "unmerged").expect("create worktree");
	fs::write(
		wt.worktree_git_root.join("unmerged.rs"),
		"pub const UNMERGED: bool = true;\n",
	)
	.expect("write task change");
	commit_worktree_changes(&wt, "task change").expect("commit task change");

	let err = remove_task_worktree(&crate_dir, &wt.worktree_git_root, Some(&wt.branch), true)
		.expect_err("unmerged branch must be preserved");
	assert!(
		err.to_string()
			.contains("refusing to delete unmerged branch"),
		"{err}"
	);
	assert!(wt.worktree_git_root.join(".git").exists());
	assert!(
		run_git(
			&repo_root,
			&[
				"rev-parse",
				"--verify",
				&format!("refs/heads/{}", wt.branch)
			],
		)
		.is_ok()
	);

	// Once merged, the exact same non-destructive call is allowed to clean up.
	run_git(&repo_root, &["merge", "--ff-only", &wt.branch]).expect("fast-forward host");
	remove_task_worktree(&crate_dir, &wt.worktree_git_root, Some(&wt.branch), true)
		.expect("clean merged worktree should be removed");
	assert!(!wt.worktree_git_root.exists());
	assert!(
		run_git(
			&repo_root,
			&[
				"rev-parse",
				"--verify",
				&format!("refs/heads/{}", wt.branch)
			],
		)
		.is_err()
	);
	let _ = fs::remove_dir_all(&repo_root);
}

#[test]
fn remove_task_worktree_reports_git_errors_without_discarding_the_worktree() {
	let (repo_root, crate_dir) = init_temp_git_repo(None);
	let wt = create_task_worktree(&crate_dir, "locked").expect("create worktree");
	let wt_str = wt.worktree_git_root.to_string_lossy().into_owned();
	run_git(&repo_root, &["worktree", "lock", &wt_str]).expect("lock worktree");

	let err = remove_task_worktree(&crate_dir, &wt.worktree_git_root, None, false)
		.expect_err("locked worktree removal must report the Git failure");
	assert!(
		err.to_string().contains("failed to remove worktree"),
		"{err}"
	);
	assert!(wt.worktree_git_root.join(".git").exists());
	assert!(
		list_managed_worktrees(&crate_dir)
			.unwrap()
			.iter()
			.any(|entry| entry.branch == wt.branch),
		"locked worktree must stay registered"
	);
	let _ = fs::remove_dir_all(&repo_root);
}

#[test]
fn force_prune_still_removes_dirty_worktree_and_unmerged_branch() {
	let (repo_root, crate_dir) = init_temp_git_repo(None);
	let wt = create_task_worktree(&crate_dir, "force").expect("create worktree");
	fs::write(wt.worktree_git_root.join("uncommitted.txt"), "discard me")
		.expect("dirty the worktree");

	let removed = prune_managed_worktrees(&crate_dir, true).expect("explicit force prune");
	assert_eq!(removed, 1);
	assert!(!wt.worktree_git_root.exists());
	assert!(
		run_git(
			&repo_root,
			&[
				"rev-parse",
				"--verify",
				&format!("refs/heads/{}", wt.branch)
			],
		)
		.is_err()
	);
	let _ = fs::remove_dir_all(&repo_root);
}
