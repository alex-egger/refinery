use super::*;

#[test]
fn current_task_context_is_none_outside_a_workspace_scope() {
	// Attribution is independent of the workspace sandbox task-local.
	assert!(current_task_context().is_none());
}
