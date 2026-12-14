//! State that lives for one run and belongs to one caller.
//!
//! The run's own tools — the scratchpad today — keep their state in memory only, keyed by the
//! caller that asked: a hosted subagent by its task number, the interactive session by its
//! tab. Nothing here is written to disk, nothing outlives the process, and one caller's share
//! is never another's.

use crate::session::current_session_scope;
use crate::workspace::current_task_context;

/// Who a run's own state belongs to: the task a hosted subagent was launched as, or the
/// interactive session a root call came from. Two callers never share a share, and a task's
/// share dies with the task.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum RunOwner {
	/// A hosted subagent, by the swarm's task number.
	Task(usize),
	/// The interactive session, by its tab's number, when the tab is named.
	Session(Option<u64>),
}

/// Who is calling a tool right now. A worker answers from its task context, the root from its
/// session scope. `None` where neither is installed: nothing then owns a share, and a run's
/// own tool refuses rather than guess at a key.
pub fn caller_key() -> Option<RunOwner> {
	if let Some(task) = current_task_context()
		&& let Some(task_id) = task.task_id
	{
		return Some(RunOwner::Task(task_id));
	}
	current_session_scope().map(|scope| RunOwner::Session(scope.interactive_id))
}

/// Drop every share the task held. Called where the swarm closes a worker out, so a finished
/// worker's pad does not linger for the rest of the run.
pub fn release_task(task_id: usize) {
	crate::scratchpad::release(RunOwner::Task(task_id));
	crate::ooda::release(RunOwner::Task(task_id));
}

#[cfg(test)]
mod tests;
