//! The two ways a completion ends without a commit: the worker failed, or committing what it
//! left failed. Either way the branch and the worktree are preserved for a person to look at.

use crate::swarm::convoy::{ConvoyAssignment, record_assignment_escalation};

/// The worker failed. Record the escalation on the task, and say what was preserved.
pub(super) fn worker_failed(
	subagent_id: usize,
	assignment: Option<ConvoyAssignment>,
	branch: &str,
	worktree_path: &str,
	error: String,
) -> String {
	if let Some(assignment) = assignment {
		let _ = record_assignment_escalation(
			&assignment,
			subagent_id,
			Some(branch.to_string()),
			format!("Subagent #{subagent_id} failed"),
			error,
			vec![format!(
				"Inspect `{worktree_path}` and resume or replace the worker."
			)],
		);
	}
	format!("[git: worker failed; `{branch}` and `{worktree_path}` were preserved]")
}

/// Committing the worktree failed. Record the escalation, and say what was preserved.
pub(super) fn commit_failed(
	subagent_id: usize,
	assignment: Option<ConvoyAssignment>,
	branch: &str,
	worktree_path: &str,
	error: String,
) -> String {
	if let Some(assignment) = assignment {
		let _ = record_assignment_escalation(
			&assignment,
			subagent_id,
			Some(branch.to_string()),
			"Failed to commit worker worktree".to_string(),
			error.clone(),
			vec![format!("Inspect `{worktree_path}` and commit manually.")],
		);
	}
	format!("[git error: {error}; `{branch}` and `{worktree_path}` preserved]")
}
