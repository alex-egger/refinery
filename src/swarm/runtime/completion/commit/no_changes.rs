//! The worker left nothing to commit.
//!
//! A task that was given a worktree is expected to change files. One that changed nothing has
//! delivered no work, so it escalates rather than completing: completing it would let dependents
//! dispatch as though its changes existed, and nothing was verified because nothing was produced.

use crate::{
	swarm::{
		convoy::{
			ConvoyAssignment, ConvoyTaskStatus, record_assignment_escalation,
			update_current_assignment_task,
		},
		worktree::{TaskWorktree, remove_task_worktree},
	},
	tools::workspace::WORKSPACE_ROOT,
};

use super::super::worker_report_receipt;

/// Escalate a task whose worktree held nothing to commit, and drop the empty worktree.
/// With no assignment there is no task to escalate on, and only the empty worktree goes.
pub(super) async fn advance(
	subagent_id: usize,
	assignment: Option<ConvoyAssignment>,
	worktree: TaskWorktree,
	branch: String,
	summary: String,
) -> String {
	let Some(assignment) = assignment else {
		let _ = remove_task_worktree(
			&WORKSPACE_ROOT,
			&worktree.worktree_git_root,
			Some(&branch),
			true,
		);
		return "[git: no changes; empty task worktree removed]".to_string();
	};

	let details = format!(
		"Worker #{subagent_id} left nothing to commit on `{branch}`. A task given a worktree is expected to change files, so nothing was verified because nothing was produced."
	);
	if update_current_assignment_task(&assignment, subagent_id, |task| {
		task.status = ConvoyTaskStatus::Escalated;
		task.subagent_id = Some(subagent_id);
		task.branch = Some(branch.clone());
		task.record_evidence(worker_report_receipt(
			&assignment,
			task.attempt,
			subagent_id,
			Some(branch.clone()),
			None,
			&details,
		));

		task.artifact_summary = Some(summary.clone());
	})
	.is_err()
	{
		return format!(
			"[git: stale no-changes completion from worker #{subagent_id} ignored; task untouched]"
		);
	}
	let _ = record_assignment_escalation(
		&assignment,
		subagent_id,
		Some(branch.clone()),
		"Worker produced no changes".to_string(),
		details,
		vec![
			"Inspect the worker result and re-dispatch with a clearer brief.".to_string(),
			"Close the task by hand if no change was needed after all.".to_string(),
		],
	);
	let _ = remove_task_worktree(
		&WORKSPACE_ROOT,
		&worktree.worktree_git_root,
		Some(&branch),
		true,
	);
	"[git: no changes; task escalated and empty worktree removed]".to_string()
}
