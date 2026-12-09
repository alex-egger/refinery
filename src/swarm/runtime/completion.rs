//! Delegated-worker completion and Git-native commit lifecycle.
//!
//! Every Convoy side effect below is fenced by the assignment's `attempt` and subagent ID. A late
//! callback from a superseded worker is reported as stale without mutating task state, recording
//! an escalation, dispatching another wave, or entering Refinery.
//!
//! Submodules:
//! - guards: the checks that stop a worker before any Git or DAG side effect.
//! - standalone: a worker with no worktree, where there is nothing to commit.
//! - commit: the worktree commit, and what it advances in the Convoy.

use crate::{
	dotenv::Env,
	swarm::{
		contract::{EvidenceKind, EvidenceReceipt},
		convoy::ConvoyAssignment,
		delegate::WorkerOutcome,
		worktree::TaskWorktree,
	},
};

mod commit;
mod guards;
mod standalone;

/// The receipt every worker report is recorded with, fenced by the assignment's attempt.
pub(super) fn worker_report_receipt(
	assignment: &ConvoyAssignment,
	attempt: u64,
	subagent_id: usize,
	branch: Option<String>,
	commit_sha: Option<String>,
	detail: impl AsRef<str>,
) -> EvidenceReceipt {
	EvidenceReceipt::new(
		EvidenceKind::WorkerReport,
		&assignment.convoy_id,
		&assignment.task_id,
		attempt,
		Some(subagent_id),
		branch,
		commit_sha,
		detail,
	)
}

/// Finish a delegated worker outside its task-local workspace, commit its Git branch, and advance Convoy state.
pub(crate) async fn finish_delegated_worker(
	subagent_id: usize,
	assignment: Option<ConvoyAssignment>,
	worktree: Option<TaskWorktree>,
	outcome: WorkerOutcome,
	env: &Env,
) -> String {
	// The guard order is load-bearing: an escalation this exact worker raised outranks a later
	// cancellation, a cancellation outranks staleness, and staleness outranks a `blocked` report.
	// All four come before any Git or DAG side effect.
	if let Some(note) =
		guards::unresolved_escalation(subagent_id, assignment.as_ref(), worktree.as_ref())
	{
		return note;
	}
	if let Some(note) = guards::cancelled(
		subagent_id,
		assignment.as_ref(),
		worktree.as_ref(),
		&outcome,
	) {
		return note;
	}
	if let Some(note) = guards::stale(subagent_id, assignment.as_ref()) {
		return note;
	}
	if let Some(note) = guards::blocked(
		subagent_id,
		assignment.as_ref(),
		worktree.as_ref(),
		&outcome,
	) {
		return note;
	}

	let Some(worktree) = worktree else {
		return standalone::finish_without_worktree(subagent_id, assignment, outcome, env)
			.await;
	};
	commit::commit_and_advance(subagent_id, assignment, worktree, outcome, env).await
}
