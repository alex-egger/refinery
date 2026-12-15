//! Convoy Refinery queue handling and DAG state updates from verified batches.
//!
//! Candidates are snapshots taken before verification; every resulting state change is applied
//! through generation-checked APIs so a task requeued during the batch cannot be overwritten.

use crate::{
	contract::{EvidenceKind, EvidenceReceipt},
	convoy::{
		ConvoyTask, ConvoyTaskStatus, EscalationInput, collect_refinery_candidates,
		record_escalation_checked, update_current_convoy_task,
	},
	refinery::{RefineryCandidate, RefineryOutcome, run_refinery_batch},
};
use refinery_base::Error;
use refinery_base::dotenv::Env;
use refinery_base::swarm_config_snapshot;
use refinery_tools::workspace::WORKSPACE_ROOT;

use super::retry::{RefineryRetryAction, apply_refinery_rejection};
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RefineryTrigger {
	/// Automatic advancement must preserve branches awaiting explicit operator approval.
	Automatic,
	/// An explicit `/refinery` action is the operator's landing approval.
	Manual,
}

/// Select candidates without allowing an automatic batch to capture manual-landing siblings.
pub(super) fn select_refinery_candidates(
	ready: Vec<(String, ConvoyTask)>,
	trigger: RefineryTrigger,
) -> Vec<(String, ConvoyTask)> {
	ready
		.into_iter()
		.filter(|(_, task)| {
			trigger == RefineryTrigger::Manual || !task.effective_contract().manual_landing
		})
		.collect()
}

pub(super) fn has_automatic_refinery_candidates(convoy_id: &str) -> bool {
	!select_refinery_candidates(
		collect_refinery_candidates(Some(convoy_id)),
		RefineryTrigger::Automatic,
	)
	.is_empty()
}

pub(super) fn has_manual_landing_candidates(convoy_id: &str) -> bool {
	collect_refinery_candidates(Some(convoy_id))
		.iter()
		.any(|(_, task)| task.effective_contract().manual_landing)
}

/// Whether a candidate branch was actually landed on the host by this batch.
pub(super) fn should_apply_landed_outcome(branch: &str, outcome: &RefineryOutcome) -> bool {
	outcome.fast_forwarded_host
		&& !branch.is_empty()
		&& outcome
			.merged_branches
			.iter()
			.any(|merged| merged == branch)
}

/// Apply a landed outcome to a task inside its generation-fenced update closure.
///
/// The receipt is deduplicated by `ConvoyTask::record_evidence`, so reapplying the same
/// observation (e.g. an idempotent retry) never adds a duplicate.
pub(super) fn apply_landed_outcome(
	task: &mut ConvoyTask,
	convoy_id: &str,
	outcome: &RefineryOutcome,
) {
	task.status = ConvoyTaskStatus::Completed;
	task.commit_sha = outcome.merged_commit.clone();
	task.record_evidence(EvidenceReceipt::new(
		EvidenceKind::Landed,
		convoy_id,
		task.id.clone(),
		task.attempt,
		task.subagent_id,
		task.branch.clone(),
		outcome.merged_commit.clone(),
		&outcome.summary,
	));
}

pub(super) struct RefineryAdvancement {
	pub outcome: RefineryOutcome,
	pub dispatch_ready: bool,
}

/// Manually merge ready branches. The batch itself is never supervisor-gated; only its automatic
/// follow-up dispatch goes through the per-Convoy scheduler.
pub(crate) async fn run_convoy_refinery(
	env: &Env,
	convoy_id: &str,
	prune: bool,
) -> Result<RefineryOutcome, Error> {
	let advancement =
		run_refinery_and_update(convoy_id, prune, RefineryTrigger::Manual).await?;
	if advancement.dispatch_ready {
		super::scheduler::automatic_dispatch(env, convoy_id).await?;
	}
	Ok(advancement.outcome)
}

/// Merge all ready branches for one Convoy and update DAG state from the verified result.
///
/// This is the single Refinery trigger core. Callers decide whether follow-up dispatch is manual,
/// automatic, or part of an already-serialized scheduler operation.
pub(super) async fn run_refinery_and_update(
	convoy_id: &str,
	prune: bool,
	trigger: RefineryTrigger,
) -> Result<RefineryAdvancement, Error> {
	let cfg = swarm_config_snapshot();
	let ready =
		select_refinery_candidates(collect_refinery_candidates(Some(convoy_id)), trigger);
	if ready.is_empty() && trigger == RefineryTrigger::Automatic {
		return Ok(RefineryAdvancement {
			outcome: RefineryOutcome {
				merged_branches: Vec::new(),
				merged_commit: None,
				failed_branches: Vec::new(),
				fast_forwarded_host: false,
				summary:
					"No automatic Refinery candidates; manual approvals remain untouched."
						.into(),
			},
			dispatch_ready: false,
		});
	}
	let candidates: Vec<RefineryCandidate> = ready
		.iter()
		.map(|(_, task)| RefineryCandidate {
			label: format!("{convoy_id}/{}", task.id),
			branch: task.branch.clone().unwrap_or_default(),
			worktree_git_root: task.worktree_git_root.clone(),
			acceptance_filter: task.acceptance_filter.clone(),
		})
		.collect();
	let outcome = run_refinery_batch(&WORKSPACE_ROOT, &candidates, prune).await?;

	let mut requeued = false;
	for (candidate_convoy, task) in &ready {
		let branch = task.branch.as_deref().unwrap_or_default();
		if should_apply_landed_outcome(branch, &outcome) {
			let _ =
				update_current_convoy_task(candidate_convoy, &task.id, task.attempt, |t| {
					apply_landed_outcome(t, candidate_convoy, &outcome);
				});
			continue;
		}
		if let Some((_, diagnostics)) = outcome
			.failed_branches
			.iter()
			.find(|(failed_branch, _)| failed_branch == branch)
		{
			let mut action = None;
			let updated =
				update_current_convoy_task(candidate_convoy, &task.id, task.attempt, |t| {
					action = Some(apply_refinery_rejection(
						t,
						branch,
						diagnostics,
						cfg.max_refinery_retries,
					));
				});
			// A stale candidate must not requeue, escalate, or trigger another dispatch.
			let Some(action) = action else {
				continue;
			};
			let Ok(updated) = updated else {
				continue;
			};
			match action {
				RefineryRetryAction::Requeue => requeued = true,
				RefineryRetryAction::Escalate => {
					let preserved_branch = if branch.is_empty() {
						"(unnamed branch)"
					} else {
						branch
					};
					let worktree = updated
						.worktree_git_root
						.as_deref()
						.map(|path| path.display().to_string())
						.unwrap_or_else(|| "unrecorded worktree".to_string());
					let details = format!(
						"Rejected Git branch `{preserved_branch}` (worktree `{worktree}`) was preserved for inspection.\n\
						 Retry budget: {} of {} used.\n\n{diagnostics}",
						updated.refinery_retries, cfg.max_refinery_retries
					);
					let _ = record_escalation_checked(EscalationInput {
						subagent_id: updated.subagent_id,
						convoy_id: Some(candidate_convoy.clone()),
						convoy_task_id: Some(task.id.clone()),
						branch: updated.branch.clone(),
						summary: format!("Refinery rejected `{}`", task.id),
						details,
						options: vec![
							format!(
								"Inspect preserved branch `{preserved_branch}` and fix the reported failure before re-dispatching."
							),
							"Resolve the escalation with a steering decision and re-dispatch the task."
								.to_string(),
						],
					}, task.attempt);
				}
			}
		}
	}

	if !outcome.merged_branches.is_empty() && !outcome.fast_forwarded_host {
		for (candidate_convoy, task) in &ready {
			if task.branch.as_ref().is_some_and(|b| {
				outcome.merged_branches.contains(b)
					&& !outcome
						.failed_branches
						.iter()
						.any(|(failed, _)| failed == b)
			}) {
				let _ = record_escalation_checked(EscalationInput {
					subagent_id: task.subagent_id,
					convoy_id: Some(candidate_convoy.clone()),
					convoy_task_id: Some(task.id.clone()),
					branch: task.branch.clone(),
					summary: format!("Verified `{}` could not fast-forward the host", task.id),
					details: outcome.summary.clone(),
					options: vec![
						"Commit/stash host edits, then merge the verified `loop/refinery` branch manually.".to_string(),
					],
				}, task.attempt);
			}
		}
	}

	// Requeued tasks are dispatched as ordinary background workers by the caller, so rejections
	// cannot recurse back into the Refinery within this call; the bounded counter caps the chain.
	let dispatch_ready = cfg.auto_refinery && (requeued || outcome.fast_forwarded_host);
	Ok(RefineryAdvancement {
		outcome,
		dispatch_ready,
	})
}
