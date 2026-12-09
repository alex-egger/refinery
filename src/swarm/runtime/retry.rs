//! Bounded Refinery fix-up retry policy and rejection application.

use crate::swarm::convoy::{ConvoyTask, ConvoyTaskStatus, TaskFeedbackKind};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RefineryRetryAction {
	Requeue,
	Escalate,
}

/// Pure retry policy: automatic fix-up retries are allowed only while budget remains.
pub(crate) fn refinery_retry_action(
	retries_used: u32,
	max_retries: u32,
) -> RefineryRetryAction {
	if retries_used < max_retries {
		RefineryRetryAction::Requeue
	} else {
		RefineryRetryAction::Escalate
	}
}

/// Apply one Refinery rejection to a task snapshot; the caller performs the returned action.
///
/// Requeued tasks retain their rejection history (including the preserved rejected branch) in
/// `prior_feedback`, while stale launch/result fields are cleared for a clean re-dispatch.
/// Exhausted rejections keep branch/worktree state for inspection and are escalated once by the
/// caller.
///
/// The rejection is recorded as structured feedback rather than appended to `prompt`: the task
/// packet clips `prompt` to a bounded field, so an appended note was truncated away before the
/// next worker could read the diagnostics it was supposed to fix.
pub(crate) fn apply_refinery_rejection(
	task: &mut ConvoyTask,
	branch: &str,
	diagnostics: &str,
	max_retries: u32,
) -> RefineryRetryAction {
	let action = refinery_retry_action(task.refinery_retries, max_retries);
	let retries = task.refinery_retries.saturating_add(1);
	let rejected_attempt = task.attempt;
	let preserved_branch = if branch.is_empty() {
		"(unnamed branch)"
	} else {
		branch
	};
	let worktree = task
		.worktree_git_root
		.as_deref()
		.map(|path| path.display().to_string())
		.unwrap_or_else(|| "unrecorded worktree".to_string());
	let commit = task
		.commit_sha
		.clone()
		.unwrap_or_else(|| "unrecorded commit".to_string());
	let rejection_note = format!(
		"Refinery rejection #{retries} of attempt {rejected_attempt} (max automatic retries: {max_retries}).\n\
		 Branch `{preserved_branch}` (worktree `{worktree}`, commit `{commit}`) was rejected and preserved; do not delete it.\n\
		 Diagnostics:\n{diagnostics}\n\
		 Fix-up directive: correct every reported failure inside your scoped `touch_paths`, re-run verification, and commit the fix before concluding."
	);
	task.record_feedback(
		TaskFeedbackKind::RefineryRejection,
		rejected_attempt,
		rejection_note,
	);
	task.refinery_retries = retries;
	if action == RefineryRetryAction::Requeue {
		// A fresh generation invalidates the rejected worker's completion callback.
		task.attempt = task.attempt.saturating_add(1);
		task.status = ConvoyTaskStatus::Pending;
		task.subagent_id = None;
		task.branch = None;
		task.commit_sha = None;
		task.worktree_git_root = None;
		task.artifact_summary = None;
	} else {
		task.status = ConvoyTaskStatus::Escalated;
	}
	action
}
