//! Unit tests for the task scope's containment and overlap detection.

use super::TaskScope;

#[test]
fn task_scope_nested_containment_and_overlap_detection() {
	let parent = TaskScope::try_new(["src/a"], ["src/a", "src/b"]).expect("parent scope");
	let valid_child =
		TaskScope::try_new(["src/a/mod.rs"], ["src/b/read_only.rs"]).expect("valid child");
	assert!(parent.contains(&valid_child));
	assert!(parent.ensure_contains(&valid_child).is_ok());

	// Unrestricted child cannot widen a restricted parent.
	assert!(!parent.contains(&TaskScope::unrestricted()));
	assert!(parent.ensure_contains(&TaskScope::unrestricted()).is_err());

	// Read-only path in parent cannot be escalated to `owns` in child.
	let write_escalation =
		TaskScope::try_new(["src/b/read_only.rs"], ["src/b/read_only.rs"]).expect("child");
	assert!(!parent.contains(&write_escalation));

	// Out-of-bounds read in child is rejected.
	let read_escalation =
		TaskScope::try_new(["src/a/mod.rs"], ["src/c/secret_file.rs"]).expect("child");
	assert!(!parent.contains(&read_escalation));

	// Overlap detection: exact, ancestor, descendant, root vs disjoint siblings.
	let s_dir = TaskScope::try_new(["src/a"], Vec::<&str>::new()).unwrap();
	let s_sub = TaskScope::try_new(["src/a/nested/file.rs"], Vec::<&str>::new()).unwrap();
	let s_sib = TaskScope::try_new(["src/a_other"], Vec::<&str>::new()).unwrap();
	let s_f1 = TaskScope::try_new(["src/a/one.rs"], Vec::<&str>::new()).unwrap();
	let s_f2 = TaskScope::try_new(["src/a/two.rs"], Vec::<&str>::new()).unwrap();

	assert!(s_dir.overlaps_owns(&s_dir).is_some());
	assert!(s_dir.overlaps_owns(&s_sub).is_some());
	assert!(s_sub.overlaps_owns(&s_dir).is_some());
	assert!(s_dir.overlaps_owns(&s_sib).is_none());
	assert!(s_f1.overlaps_owns(&s_f2).is_none());
	assert!(s_dir.overlaps_owns(&TaskScope::unrestricted()).is_none());
}
