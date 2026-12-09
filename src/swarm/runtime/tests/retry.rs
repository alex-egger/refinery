//! Retry policy tests for the swarm runtime.

use super::support::rejected_task;
use crate::swarm::convoy::{ConvoyTaskStatus, TaskFeedbackKind};
use crate::swarm::runtime::retry::{
	RefineryRetryAction, apply_refinery_rejection, refinery_retry_action,
};

#[test]
fn retry_policy_requeues_below_cap_and_escalates_at_cap() {
	assert_eq!(refinery_retry_action(0, 2), RefineryRetryAction::Requeue);
	assert_eq!(refinery_retry_action(1, 2), RefineryRetryAction::Requeue);
	assert_eq!(refinery_retry_action(2, 2), RefineryRetryAction::Escalate);
	assert_eq!(refinery_retry_action(0, 0), RefineryRetryAction::Escalate);
}

#[test]
fn below_cap_rejection_requeues_with_fixup_history_and_no_stale_fields() {
	let mut task = rejected_task(0);
	let action =
		apply_refinery_rejection(&mut task, "loop/task-42", "cargo check failed on line 7", 2);

	assert_eq!(action, RefineryRetryAction::Requeue);
	assert_eq!(task.status, ConvoyTaskStatus::Pending);
	assert_eq!(task.refinery_retries, 1);
	assert_eq!(task.attempt, 6);
	assert!(task.subagent_id.is_none());
	assert!(task.branch.is_none());
	assert!(task.commit_sha.is_none());
	assert!(task.worktree_git_root.is_none());
	assert!(task.artifact_summary.is_none());
	let feedback = task
		.prior_feedback
		.last()
		.expect("rejection feedback")
		.clone();
	assert_eq!(feedback.kind, TaskFeedbackKind::RefineryRejection);
	assert_eq!(
		feedback.attempt, 5,
		"feedback names the rejected generation"
	);
	assert!(feedback.detail.contains("loop/task-42"));
	assert!(feedback.detail.contains("cargo check failed on line 7"));
	assert!(feedback.detail.contains("Fix-up directive"));
	assert_eq!(
		task.prompt, "Implement the fix.",
		"rejection feedback must not be appended to the clipped prompt"
	);
}

#[test]
fn at_cap_rejection_escalates_and_preserves_the_rejected_branch() {
	let mut task = rejected_task(2);
	let action = apply_refinery_rejection(&mut task, "loop/task-42", "still failing", 2);

	assert_eq!(action, RefineryRetryAction::Escalate);
	assert_eq!(task.status, ConvoyTaskStatus::Escalated);
	assert_eq!(task.refinery_retries, 3);
	assert_eq!(task.branch.as_deref(), Some("loop/task-42"));
	assert!(task.worktree_git_root.is_some());
	let feedback = task
		.prior_feedback
		.last()
		.expect("rejection feedback")
		.clone();
	assert_eq!(feedback.kind, TaskFeedbackKind::RefineryRejection);
	assert!(feedback.detail.contains("still failing"));
	assert!(feedback.detail.contains("loop/task-42"));
	assert_eq!(task.prompt, "Implement the fix.");
}

#[test]
fn zero_cap_rejection_escalates_without_any_requeue() {
	let mut task = rejected_task(0);
	let action = apply_refinery_rejection(&mut task, "loop/task-42", "broken", 0);

	assert_eq!(action, RefineryRetryAction::Escalate);
	assert_eq!(task.status, ConvoyTaskStatus::Escalated);
	assert_eq!(task.refinery_retries, 1);
	assert!(task.branch.is_some());
}
