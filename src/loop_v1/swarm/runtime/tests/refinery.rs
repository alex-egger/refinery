//! Refinery outcome application tests for the swarm runtime.

use super::support::{landed_outcome, rejected_task};
use crate::loop_v1::swarm::contract::{EVIDENCE_DETAIL_MAX_CHARS, EvidenceKind, TaskContract};
use crate::loop_v1::swarm::convoy::ConvoyTaskStatus;
use crate::loop_v1::swarm::runtime::refinery::{
	RefineryTrigger, apply_landed_outcome, select_refinery_candidates,
	should_apply_landed_outcome,
};

#[test]
fn landed_refinery_outcome_records_merged_identity_and_commit() {
	let mut task = rejected_task(1);
	let outcome = landed_outcome("loop/task-42", "mergedsha123", "verified and merged");
	assert!(should_apply_landed_outcome("loop/task-42", &outcome));
	apply_landed_outcome(&mut task, "convoy-1", &outcome);

	assert_eq!(task.status, ConvoyTaskStatus::Completed);
	assert_eq!(task.commit_sha.as_deref(), Some("mergedsha123"));
	assert_eq!(task.evidence.len(), 1);
	let receipt = &task.evidence[0];
	assert_eq!(receipt.kind, EvidenceKind::Landed);
	assert_eq!(receipt.convoy_id, "convoy-1");
	assert_eq!(receipt.task_id, "task-a");
	assert_eq!(receipt.attempt, 5);
	assert_eq!(receipt.subagent_id, Some(42));
	assert_eq!(receipt.branch.as_deref(), Some("loop/task-42"));
	assert_eq!(receipt.commit_sha.as_deref(), Some("mergedsha123"));
	assert_eq!(receipt.detail, "verified and merged");
}

#[test]
fn repeated_landed_application_replaces_deduplicated_receipt() {
	let mut task = rejected_task(0);
	let outcome = landed_outcome("loop/task-42", "mergedsha123", "first observation");
	apply_landed_outcome(&mut task, "convoy-1", &outcome);
	let mut replacement = outcome.clone();
	replacement.summary = "replacement observation".into();
	apply_landed_outcome(&mut task, "convoy-1", &replacement);

	assert_eq!(
		task.evidence.len(),
		1,
		"idempotent update must not duplicate a receipt"
	);
	assert_eq!(task.evidence[0].detail, "replacement observation");
	assert_eq!(task.commit_sha.as_deref(), Some("mergedsha123"));
}

#[test]
fn landed_receipt_is_skipped_without_host_fast_forward() {
	let mut task = rejected_task(0);
	let mut outcome = landed_outcome("loop/task-42", "mergedsha123", "verified only");
	assert!(should_apply_landed_outcome("loop/task-42", &outcome));
	outcome.fast_forwarded_host = false;
	assert!(!should_apply_landed_outcome("loop/task-42", &outcome));
	if should_apply_landed_outcome("loop/task-42", &outcome) {
		apply_landed_outcome(&mut task, "convoy-1", &outcome);
	}
	assert!(task.evidence.is_empty());
	assert_eq!(task.status, ConvoyTaskStatus::ReadyForRefinery);

	outcome.fast_forwarded_host = true;
	assert!(!should_apply_landed_outcome("loop/other-branch", &outcome));
	assert!(
		!should_apply_landed_outcome("", &outcome),
		"empty candidate must not land"
	);
}

#[test]
fn landed_receipt_detail_is_bounded() {
	let mut task = rejected_task(0);
	let summary = "x".repeat(EVIDENCE_DETAIL_MAX_CHARS + 128);
	apply_landed_outcome(
		&mut task,
		"convoy-1",
		&landed_outcome("loop/task-42", "mergedsha123", summary),
	);
	assert_eq!(
		task.evidence[0].detail.chars().count(),
		EVIDENCE_DETAIL_MAX_CHARS
	);
}

#[test]
fn automatic_candidates_exclude_manual_landing_and_manual_approval_includes_them() {
	let ordinary = || {
		let mut task = rejected_task(0);
		task.id = "ordinary".into();
		task.branch = Some("loop/ordinary".into());
		task
	};
	let manual = || {
		let mut task = rejected_task(0);
		task.id = "manual".into();
		task.branch = Some("loop/manual".into());
		task.contract = Some(TaskContract {
			manual_landing: true,
			..TaskContract::default()
		});
		task
	};
	let ready = || {
		vec![
			("convoy-1".into(), ordinary()),
			("convoy-1".into(), manual()),
		]
	};

	let automatic = select_refinery_candidates(ready(), RefineryTrigger::Automatic);
	assert_eq!(automatic.len(), 1);
	assert_eq!(automatic[0].1.id, "ordinary");
	let manual_only = select_refinery_candidates(
		vec![("convoy-1".into(), manual())],
		RefineryTrigger::Automatic,
	);
	assert!(manual_only.is_empty());

	let approved = select_refinery_candidates(ready(), RefineryTrigger::Manual);
	assert_eq!(approved.len(), 2);
	assert!(approved.iter().any(|(_, task)| task.id == "manual"));
}
