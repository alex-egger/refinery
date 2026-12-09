use super::*;

#[test]
fn read_only_scope_is_restricted_and_cannot_be_widened() {
	let parent = TaskScope::read_only();
	assert!(!parent.is_unrestricted());
	assert!(parent.ensure_contains(&TaskScope::default()).is_err());
	let files = vec!["src/lib.rs".to_string(), "README.md".to_string()];
	assert_eq!(parent.off_scope_files_rel(&files), files);
}
