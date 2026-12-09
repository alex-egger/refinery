//! The worker left nothing to commit: close the task with its report, drop the empty worktree,
//! and start the next wave.

use crate::{
	dotenv::Env,
	swarm::{
		convoy::{ConvoyAssignment, ConvoyTaskStatus, update_current_assignment_task},
		worktree::{TaskWorktree, remove_task_worktree},
	},
	tools::workspace::WORKSPACE_ROOT,
};

use super::super::super::scheduler::automatic_dispatch;
use super::super::worker_report_receipt;

/// Close the task with the worker's own report as its evidence, remove the empty worktree, and
/// dispatch the next wave. With no assignment there is no task to close and nothing is removed.
pub(super) async fn advance(
	subagent_id: usize,
	assignment: Option<ConvoyAssignment>,
	worktree: TaskWorktree,
	branch: String,
	summary: String,
	env: &Env,
) -> String {
	if let Some(assignment) = assignment {
		if update_current_assignment_task(&assignment, subagent_id, |task| {
			task.status = ConvoyTaskStatus::Completed;
			task.record_evidence(worker_report_receipt(
				&assignment,
				task.attempt,
				subagent_id,
				Some(branch.clone()),
				None,
				&summary,
			));

			task.artifact_summary = Some(summary);
			task.branch = Some(branch.clone());
		})
		.is_err()
		{
			return format!(
				"[git: stale no-changes completion from worker #{subagent_id} ignored; task untouched]"
			);
		}
		let _ = remove_task_worktree(
			&WORKSPACE_ROOT,
			&worktree.worktree_git_root,
			Some(&branch),
			true,
		);
		if let Err(error) = automatic_dispatch(env, &assignment.convoy_id).await {
			return format!("[git: no changes; next-wave dispatch failed: {error}]");
		}
	}
	"[git: no changes; empty task worktree removed]".to_string()
}
