use super::*;

fn info(merge_class: WorktreeMergeClass, is_refinery: bool) -> ManagedWorktreeInfo {
	ManagedWorktreeInfo {
		path: PathBuf::from("/tmp/wt"),
		branch: "loop/task-1".to_string(),
		head_sha: "abc123".to_string(),
		is_refinery,
		dirty: false,
		merge_class,
	}
}

#[test]
fn classification_failure_fails_closed_as_unknown_and_actionable() {
	let failed = Err("git branch --merged failed".to_string());
	assert_eq!(
		classify_merge_class(&failed, "loop/task-1"),
		WorktreeMergeClass::Unknown
	);
	assert!(worktree_is_actionable(&info(
		WorktreeMergeClass::Unknown,
		false
	)));
	assert!(!worktree_is_actionable(&info(
		WorktreeMergeClass::Unknown,
		true
	)));
}

#[test]
fn merged_branches_are_not_actionable_but_candidates_are() {
	let merged = Ok(BTreeSet::from(["loop/task-1".to_string()]));
	assert_eq!(
		classify_merge_class(&merged, "loop/task-1"),
		WorktreeMergeClass::Merged
	);
	assert_eq!(
		classify_merge_class(&merged, "loop/task-2"),
		WorktreeMergeClass::Candidate
	);
	assert_eq!(
		classify_merge_class(&merged, ""),
		WorktreeMergeClass::Unknown
	);
	assert!(!worktree_is_actionable(&info(
		WorktreeMergeClass::Merged,
		false
	)));
	assert!(worktree_is_actionable(&info(
		WorktreeMergeClass::Candidate,
		false
	)));
}
