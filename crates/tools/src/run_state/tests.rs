use refinery_base::config::active_budget;

use super::*;
use crate::session::{SessionScope, with_session_scope};
use crate::workspace::{SwarmTaskContext, with_task_workspace};

#[tokio::test]
async fn the_root_answers_from_its_interactive_session() {
	let scope = SessionScope::interactive(7, active_budget());
	with_session_scope(scope, async {
		assert_eq!(caller_key(), Some(RunOwner::Session(Some(7))));
	})
	.await;
}

#[tokio::test]
async fn a_worker_answers_from_its_task() {
	let mut context = SwarmTaskContext::new_root(0, 4);
	context.task_id = Some(3);
	with_task_workspace(context, async {
		assert_eq!(caller_key(), Some(RunOwner::Task(3)));
	})
	.await;
}

#[tokio::test]
async fn a_call_outside_any_scope_is_nobody_s_and_no_pad_is_served_to_it() {
	assert_eq!(caller_key(), None);
}
