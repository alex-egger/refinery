use super::*;
use crate::workspace::{SwarmTaskContext, with_task_workspace};
use std::fs;
use std::sync::atomic::{AtomicUsize, Ordering};

static DIFF_ADDED_SEQ: AtomicUsize = AtomicUsize::new(1);

#[test]
fn checkpoint_fallback_requires_an_implicit_target_and_empty_git_diff() {
	assert!(should_fall_back_to_checkpoint("", ""));
	assert!(should_fall_back_to_checkpoint("", " \n"));
	assert!(!should_fall_back_to_checkpoint("git", ""));
	assert!(!should_fall_back_to_checkpoint("", "git diff:\n"));
}

#[tokio::test]
async fn checkpoint_diff_includes_added_files_without_duplicate_stat_header() {
	let root = std::env::temp_dir().join(format!(
		"workspace-diff-added-{}-{}",
		std::process::id(),
		DIFF_ADDED_SEQ.fetch_add(1, Ordering::Relaxed)
	));
	let _ = fs::remove_dir_all(&root);
	fs::create_dir_all(root.join("src")).unwrap();
	fs::write(root.join("src/tracked.rs"), "fn tracked() {}\n").unwrap();
	let name = format!(
		"diff-added-{}-{}",
		std::process::id(),
		DIFF_ADDED_SEQ.fetch_add(1, Ordering::Relaxed)
	);

	let ctx = SwarmTaskContext::new_root(1, 4).with_worktree(root.clone());
	with_task_workspace(ctx, async {
		CHECKPOINT_MGR.save(Some(&name), None, None).unwrap();
		fs::write(root.join("src/tracked.rs"), "fn tracked_changed() {}\n").unwrap();
		fs::write(root.join("src/added.rs"), "pub fn fresh() {}\n").unwrap();

		let full = workspace_diff_exec(WorkspaceDiffArgs {
			target: Some(name.clone()),
			..Default::default()
		})
		.await
		.unwrap();
		assert!(full.contains("+++ b/src/added.rs"), "{full}");
		assert!(full.contains("+pub fn fresh()"), "{full}");
		assert!(full.contains("--- a/src/tracked.rs"), "{full}");
		assert!(
			!full.contains("  A src/added.rs"),
			"stat header duplicated: {full}"
		);
		assert!(
			!full.contains("  M src/tracked.rs"),
			"stat header duplicated: {full}"
		);

		let stat = workspace_diff_exec(WorkspaceDiffArgs {
			target: Some(name.clone()),
			stat: Some(true),
			..Default::default()
		})
		.await
		.unwrap();
		assert!(stat.contains("  A src/added.rs"), "{stat}");
		assert!(stat.contains("  M src/tracked.rs"), "{stat}");
	})
	.await;

	let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn test_workspace_diff_exec_against_checkpoint() {
	// Save a named checkpoint
	let cp = CHECKPOINT_MGR
		.save(Some("diff-unit-test"), Some("for testing"), None)
		.unwrap();
	assert_eq!(cp.name, "diff-unit-test");

	let args = WorkspaceDiffArgs {
		target: Some("diff-unit-test".to_string()),
		stat: Some(true),
		..Default::default()
	};

	let res = workspace_diff_exec(args).await.unwrap();
	assert!(res.contains("0 modifications relative to checkpoint 'diff-unit-test'"));
}
