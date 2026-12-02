//! Dirty-host preflight tests.

use std::fs;

use crate::loop_v1::swarm::{
	refinery_guards::{
		ensure_host_tree_clean,
		test_support::{git, head_sha},
	},
	worktree::{resolve_repo_layout, tests::init_temp_git_repo},
};

#[test]
fn dirty_host_preflight_rejects_untracked_only_without_mutation() {
	let (repo_root, crate_dir) = init_temp_git_repo(None);
	let layout = resolve_repo_layout(&crate_dir).expect("repo layout");
	ensure_host_tree_clean(&layout).expect("an initially clean host must pass preflight");

	let head_before = head_sha(&layout.git_root);
	fs::write(crate_dir.join("scratch.txt"), "untracked work\n")
		.expect("write untracked file");
	let status_before = git(&layout.git_root, &["status", "--porcelain"]);

	let error = ensure_host_tree_clean(&layout)
		.expect_err("untracked non-ignored files must be refused")
		.to_string();
	assert!(error.contains("dirty host working tree"), "{error}");
	assert!(error.contains("scratch.txt"), "{error}");
	assert!(error.contains("git status --short"), "{error}");

	assert_eq!(head_sha(&layout.git_root), head_before);
	assert_eq!(
		git(&layout.git_root, &["status", "--porcelain"]),
		status_before
	);
	assert_eq!(
		fs::read_to_string(crate_dir.join("scratch.txt")).expect("file intact"),
		"untracked work\n"
	);
	assert!(!layout.worktrees_base.join("_refinery").exists());
	let _ = fs::remove_dir_all(&repo_root);
}
