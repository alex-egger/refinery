//! Refinery tip preservation tests.

use std::fs;

use crate::loop_v1::swarm::{
	refinery_guards::{
		ensure_refinery_branch_is_landable,
		test_support::{git, head_sha, make_unlanded_refinery_tip},
	},
	worktree::{resolve_repo_layout, tests::init_temp_git_repo},
};

#[test]
fn unlanded_refinery_tip_is_refused_without_resetting_anything() {
	let (repo_root, crate_dir) = init_temp_git_repo(None);
	let layout = resolve_repo_layout(&crate_dir).expect("repo layout");
	let initial_head = head_sha(&layout.git_root);
	let tip = make_unlanded_refinery_tip(&layout.git_root, &initial_head);

	let error = ensure_refinery_branch_is_landable(&layout, &initial_head)
		.expect_err("unlanded loop/refinery commits must be refused")
		.to_string();
	assert!(
		error.contains("Unlanded loop/refinery commits"),
		"unexpected refusal: {error}"
	);

	// The guard must be read-only: neither HEAD nor the refinery tip may be reset away.
	assert_eq!(head_sha(&layout.git_root), initial_head);
	assert_eq!(
		git(&layout.git_root, &["rev-parse", "refs/heads/loop/refinery"]),
		tip
	);
	assert!(git(&layout.git_root, &["status", "--porcelain"]).is_empty());

	let _ = fs::remove_dir_all(&repo_root);
}

#[test]
fn refinery_tip_equal_to_host_head_is_accepted() {
	let (repo_root, crate_dir) = init_temp_git_repo(None);
	let layout = resolve_repo_layout(&crate_dir).expect("repo layout");
	let initial_head = head_sha(&layout.git_root);
	git(
		&layout.git_root,
		&["branch", "loop/refinery", &initial_head],
	);

	ensure_refinery_branch_is_landable(&layout, &initial_head)
		.expect("a refinery tip already equal to HEAD must be accepted");
	assert_eq!(head_sha(&layout.git_root), initial_head);
	assert_eq!(
		git(&layout.git_root, &["rev-parse", "refs/heads/loop/refinery"]),
		initial_head
	);

	let _ = fs::remove_dir_all(&repo_root);
}

#[test]
fn refinery_tip_ancestor_of_host_head_is_accepted() {
	let (repo_root, crate_dir) = init_temp_git_repo(None);
	let layout = resolve_repo_layout(&crate_dir).expect("repo layout");
	let base = head_sha(&layout.git_root);
	git(&layout.git_root, &["branch", "loop/refinery", &base]);

	// Land a later commit on the host, leaving the refinery tip strictly behind HEAD.
	fs::write(
		layout.git_root.join("landed.rs"),
		"pub const LANDED: bool = true;\n",
	)
	.expect("write landed file");
	git(&layout.git_root, &["add", "-A"]);
	git(
		&layout.git_root,
		&["commit", "--no-gpg-sign", "-m", "landed after refinery"],
	);
	let landed_head = head_sha(&layout.git_root);
	assert_ne!(landed_head, base);

	ensure_refinery_branch_is_landable(&layout, &landed_head)
		.expect("an already-landed (ancestor) refinery tip must be accepted");
	assert_eq!(head_sha(&layout.git_root), landed_head);
	assert_eq!(
		git(&layout.git_root, &["rev-parse", "refs/heads/loop/refinery"]),
		base
	);

	let _ = fs::remove_dir_all(&repo_root);
}
