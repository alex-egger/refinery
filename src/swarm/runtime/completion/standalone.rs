//! A worker with no worktree: there is nothing to commit, so only Convoy state moves.

use crate::{
	dotenv::Env,
	swarm::{
		convoy::{
			ConvoyAssignment, ConvoyTaskStatus, record_assignment_escalation,
			update_current_assignment_task,
		},
		delegate::WorkerOutcome,
		worker_result::artifact_summary_for_raw,
	},
};

use super::{super::scheduler::automatic_dispatch, worker_report_receipt};

/// Close out a worker that never had a worktree of its own.
pub(super) async fn finish_without_worktree(
	subagent_id: usize,
	assignment: Option<ConvoyAssignment>,
	outcome: WorkerOutcome,
	env: &Env,
) -> String {
	let Some(assignment) = assignment else {
		return String::new();
	};
	match outcome {
		WorkerOutcome::Completed(raw) => {
			let summary = artifact_summary_for_raw(&raw);
			if update_current_assignment_task(&assignment, subagent_id, |task| {
				task.status = ConvoyTaskStatus::Completed;
				task.record_evidence(worker_report_receipt(
					&assignment,
					task.attempt,
					subagent_id,
					None,
					None,
					&summary,
				));

				task.artifact_summary = Some(summary);
			})
			.is_err()
			{
				return format!(
					"[git: stale completion from worker #{subagent_id} ignored; task untouched]"
				);
			}
			if let Err(error) = automatic_dispatch(env, &assignment.convoy_id).await {
				return format!(
					"Convoy task completed, but next-wave dispatch failed: {error}"
				);
			}
		}
		WorkerOutcome::Failed(error) => {
			let _ = record_assignment_escalation(
				&assignment,
				subagent_id,
				None,
				format!("Subagent #{subagent_id} failed"),
				error,
				vec![
					"Inspect the subagent result and re-dispatch after steering.".to_string(),
				],
			);
		}
		WorkerOutcome::Cancelled => {}
	}
	String::new()
}
