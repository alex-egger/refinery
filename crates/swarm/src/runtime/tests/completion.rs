//! Worker completion fencing and escalation lifecycle tests for the swarm runtime.

use std::path::PathBuf;

use super::support::{claimed_convoy, escalations_for, task_of, test_env};
use crate::convoy::{
	ConvoyAssignment, ConvoyTaskSpec, ConvoyTaskStatus, ConvoyUpdateRejected, EscalationInput,
	EscalationRecord, claim_ready_wave, create_convoy, current_assignment_task, get_convoy,
	list_escalations, record_assignment_escalation, record_escalation, resolve_escalation,
	update_convoy_task, update_current_assignment_task,
};
use crate::delegate::WorkerOutcome;
use crate::runtime::finish_delegated_worker;
use crate::worktree::TaskWorktree;
use refinery_base::dotenv::Env;

#[tokio::test]
async fn cancelled_convoy_worker_stays_pending_without_escalation_or_commit() {
	let env =
		Env::from_toml_str("personal = \"sk-test\"\nor_url = \"https://example.test/v1\"")
			.expect("minimal env");
	let convoy = create_convoy(
		"Cancellation test",
		"Cancellation must not terminate Convoy tasks",
		vec![ConvoyTaskSpec {
			id: "cancel-worker".into(),
			title: "Cancel worker".into(),
			prompt: "do work".into(),
			role: Some("polecat".into()),
			touch_paths: vec!["src/lib.rs".into()],
			..Default::default()
		}],
	)
	.expect("valid convoy");
	let worktree = TaskWorktree {
		slug: "cancel-worker".into(),
		branch: "loop/task-cancel-worker".into(),
		worktree_git_root: PathBuf::from("/tmp/loop-worktrees/cancel-worker"),
		worktree_crate_root: PathBuf::from("/tmp/loop-worktrees/cancel-worker"),
		base_commit: "deadbeef".into(),
	};
	let preserved_root = worktree.worktree_git_root.clone();
	update_convoy_task(&convoy.id, "cancel-worker", |task| {
		task.status = ConvoyTaskStatus::Running;
		task.subagent_id = Some(77);
		task.branch = Some(worktree.branch.clone());
		task.worktree_git_root = Some(preserved_root.clone());
		task.commit_sha = Some("stale-sha".into());
		task.artifact_summary = Some("stale result".into());
	});
	let escalations_before = list_escalations(false)
		.iter()
		.filter(|record| record.convoy_id.as_deref() == Some(convoy.id.as_str()))
		.count();

	let note = finish_delegated_worker(
		77,
		Some(ConvoyAssignment {
			convoy_id: convoy.id.clone(),
			task_id: "cancel-worker".into(),
			attempt: 0,
		}),
		Some(worktree),
		WorkerOutcome::Cancelled,
		&env,
	)
	.await;

	let mut updated = get_convoy(&convoy.id).expect("convoy still present");
	let task = updated.tasks.remove(0);
	assert_eq!(task.status, ConvoyTaskStatus::Pending);
	assert!(
		task.subagent_id.is_none(),
		"cancelled task must stay re-dispatchable and must not be auto-dispatched"
	);
	assert_eq!(task.branch.as_deref(), Some("loop/task-cancel-worker"));
	assert_eq!(
		task.worktree_git_root.as_deref(),
		Some(preserved_root.as_path())
	);
	assert!(
		task.artifact_summary
			.as_deref()
			.is_some_and(|summary| summary.to_ascii_lowercase().contains("cancel")),
		"cancelled task must carry an inspection note"
	);
	assert_eq!(
		list_escalations(false)
			.iter()
			.filter(|record| record.convoy_id.as_deref() == Some(convoy.id.as_str()))
			.count(),
		escalations_before,
		"cancellation must not create an escalation"
	);
	assert!(note.to_ascii_lowercase().contains("cancel"));
}

#[tokio::test]
async fn stale_success_is_ignored_and_current_attempt_completes() {
	let env = test_env();
	let (convoy, current) = claimed_convoy("fence-success");
	assert_eq!(current.attempt, 1);
	let stale = ConvoyAssignment {
		attempt: 0,
		..current.clone()
	};
	let stale_worktree = TaskWorktree {
		slug: "fence-success".into(),
		branch: "loop/task-stale".into(),
		worktree_git_root: PathBuf::from("/tmp/loop-worktrees/fence-success"),
		worktree_crate_root: PathBuf::from("/tmp/loop-worktrees/fence-success"),
		base_commit: "deadbeef".into(),
	};

	let note = finish_delegated_worker(
		77,
		Some(stale.clone()),
		None,
		WorkerOutcome::Completed("stale summary".into()),
		&env,
	)
	.await;
	assert!(note.contains("stale"), "{note}");
	let task = task_of(&convoy.id);
	assert_eq!(task.status, ConvoyTaskStatus::Running);
	assert_eq!(task.attempt, 1);
	assert!(task.artifact_summary.is_none());

	let commit_note = finish_delegated_worker(
		77,
		Some(stale),
		Some(stale_worktree),
		WorkerOutcome::Completed("stale commit".into()),
		&env,
	)
	.await;
	assert!(commit_note.contains("stale"), "{commit_note}");
	assert_eq!(task_of(&convoy.id).status, ConvoyTaskStatus::Running);

	let note = finish_delegated_worker(
		77,
		Some(current),
		None,
		WorkerOutcome::Completed("current summary".into()),
		&env,
	)
	.await;
	assert!(!note.contains("stale"), "{note}");
	let task = task_of(&convoy.id);
	assert_eq!(task.status, ConvoyTaskStatus::Completed);
	assert_eq!(task.artifact_summary.as_deref(), Some("current summary"));
	assert_eq!(task.attempt, 1);
}

#[tokio::test]
async fn stale_failure_and_cancellation_leave_task_and_escalations_untouched() {
	let env = test_env();
	let (convoy, current) = claimed_convoy("fence-failure");
	update_convoy_task(&convoy.id, "fence-failure", |task| {
		task.branch = Some("loop/task-77".into());
		task.commit_sha = Some("stale-sha".into());
		task.worktree_git_root = Some(PathBuf::from("/tmp/loop-worktrees/fence-failure"));
		task.artifact_summary = Some("keep me".into());
	});
	let escalations_before = list_escalations(false)
		.iter()
		.filter(|record| record.convoy_id.as_deref() == Some(convoy.id.as_str()))
		.count();
	let stale = ConvoyAssignment {
		attempt: 0,
		..current
	};
	let worktree = TaskWorktree {
		slug: "fence-failure".into(),
		branch: "loop/task-77".into(),
		worktree_git_root: PathBuf::from("/tmp/loop-worktrees/fence-failure"),
		worktree_crate_root: PathBuf::from("/tmp/loop-worktrees/fence-failure"),
		base_commit: "deadbeef".into(),
	};

	let failed = finish_delegated_worker(
		77,
		Some(stale.clone()),
		Some(worktree.clone()),
		WorkerOutcome::Failed("stale error".into()),
		&env,
	)
	.await;
	let cancelled = finish_delegated_worker(
		77,
		Some(stale),
		Some(worktree),
		WorkerOutcome::Cancelled,
		&env,
	)
	.await;
	assert!(failed.contains("stale"), "{failed}");
	assert!(cancelled.contains("stale"), "{cancelled}");

	let task = task_of(&convoy.id);
	assert_eq!(task.status, ConvoyTaskStatus::Running);
	assert_eq!(task.subagent_id, Some(77));
	assert_eq!(task.artifact_summary.as_deref(), Some("keep me"));
	assert_eq!(task.branch.as_deref(), Some("loop/task-77"));
	assert_eq!(task.attempt, 1);
	assert_eq!(
		list_escalations(false)
			.iter()
			.filter(|record| record.convoy_id.as_deref() == Some(convoy.id.as_str()))
			.count(),
		escalations_before
	);
}

#[test]
fn manual_requeue_advances_attempt_and_preserves_branch_history() {
	let (convoy, current) = claimed_convoy("fence-requeue");
	let old_worktree = PathBuf::from("/tmp/loop-worktrees/fence-requeue");
	update_convoy_task(&convoy.id, "fence-requeue", |task| {
		task.branch = Some("loop/task-77".into());
		task.commit_sha = Some("stale-sha".into());
		task.worktree_git_root = Some(old_worktree.clone());
		task.artifact_summary = Some("stale result".into());
	});
	let escalation = record_escalation(EscalationInput {
		subagent_id: Some(77),
		convoy_id: Some(convoy.id.clone()),
		convoy_task_id: Some("fence-requeue".into()),
		branch: Some("loop/task-77".into()),
		summary: "blocked".into(),
		details: "needs a decision".into(),
		options: vec![],
	});
	assert_eq!(task_of(&convoy.id).status, ConvoyTaskStatus::Escalated);

	resolve_escalation(escalation.id, "merge carefully", true).expect("resolved");
	let task = task_of(&convoy.id);
	assert_eq!(task.status, ConvoyTaskStatus::Pending);
	assert_eq!(task.attempt, current.attempt + 1);
	assert!(task.subagent_id.is_none());
	assert!(task.branch.is_none());
	assert!(task.commit_sha.is_none());
	assert!(task.worktree_git_root.is_none());
	assert!(task.artifact_summary.is_none());
	assert!(task.prompt.contains("merge carefully"));
	assert!(task.prompt.contains("loop/task-77"));
	assert!(task.prompt.contains(&old_worktree.display().to_string()));

	let wave = claim_ready_wave(&convoy.id).expect("requeue claim");
	assert_eq!(wave[0].1.attempt, task.attempt + 1);
}

#[test]
fn checked_assignment_apis_distinguish_stale_attempt_and_subagent() {
	let (convoy, current) = claimed_convoy("fence-check");
	let stale_attempt = ConvoyAssignment {
		attempt: 0,
		..current.clone()
	};
	assert_eq!(
		current_assignment_task(&stale_attempt, 77).unwrap_err(),
		ConvoyUpdateRejected::StaleAttempt {
			expected: 0,
			actual: 1,
		}
	);
	assert_eq!(
		current_assignment_task(&current, 78).unwrap_err(),
		ConvoyUpdateRejected::StaleSubagent {
			expected: 78,
			actual: Some(77),
		}
	);
	assert!(
		update_current_assignment_task(&stale_attempt, 77, |task| task.status =
			ConvoyTaskStatus::Completed,)
		.is_err()
	);
	assert_eq!(task_of(&convoy.id).status, ConvoyTaskStatus::Running);
}

#[tokio::test]
async fn normal_completion_after_blocker_preserves_escalated_state() {
	let env = test_env();
	let task_id = "blocker-normal";
	let (convoy, assignment) = claimed_convoy(task_id);
	let worktree = TaskWorktree {
		slug: task_id.into(),
		branch: "loop/task-77".into(),
		worktree_git_root: PathBuf::from("/tmp/loop-worktrees/blocker-normal"),
		worktree_crate_root: PathBuf::from("/tmp/loop-worktrees/blocker-normal"),
		base_commit: "deadbeef".into(),
	};
	update_convoy_task(&convoy.id, task_id, |task| {
		task.branch = Some(worktree.branch.clone());
		task.commit_sha = Some("blocker-sha".into());
		task.worktree_git_root = Some(worktree.worktree_git_root.clone());
	});
	let escalation = record_escalation(EscalationInput {
		subagent_id: Some(77),
		convoy_id: Some(convoy.id.clone()),
		convoy_task_id: Some(task_id.into()),
		branch: Some(worktree.branch.clone()),
		summary: "blocked".into(),
		details: "needs a decision".into(),
		options: vec![],
	});
	assert_eq!(escalation.attempt, assignment.attempt);
	assert_eq!(task_of(&convoy.id).status, ConvoyTaskStatus::Escalated);
	let before = escalations_for(&convoy.id).len();

	let note = finish_delegated_worker(
		77,
		Some(assignment.clone()),
		Some(worktree.clone()),
		WorkerOutcome::Completed("worker thinks it succeeded".into()),
		&env,
	)
	.await;
	assert!(note.contains("escalation"), "{note}");
	assert!(note.contains("preserved"), "{note}");
	let task = task_of(&convoy.id);
	assert_eq!(task.status, ConvoyTaskStatus::Escalated);
	assert_eq!(task.subagent_id, Some(77));
	assert_eq!(task.attempt, assignment.attempt);
	assert_eq!(task.branch.as_deref(), Some(worktree.branch.as_str()));
	assert_eq!(task.commit_sha.as_deref(), Some("blocker-sha"));
	assert_eq!(
		task.worktree_git_root.as_deref(),
		Some(worktree.worktree_git_root.as_path())
	);
	assert_eq!(escalations_for(&convoy.id).len(), before);

	// A late return without a worktree must be suppressed by the same guard.
	let note = finish_delegated_worker(
		77,
		Some(assignment),
		None,
		WorkerOutcome::Completed("again".into()),
		&env,
	)
	.await;
	assert!(note.contains("escalation"), "{note}");
	let task = task_of(&convoy.id);
	assert_eq!(task.status, ConvoyTaskStatus::Escalated);
	assert_eq!(task.attempt, 1);
	assert_eq!(escalations_for(&convoy.id).len(), before);
}

#[tokio::test]
async fn cancellation_after_blocker_keeps_escalated_state() {
	let env = test_env();
	let task_id = "blocker-cancel";
	let (convoy, assignment) = claimed_convoy(task_id);
	let worktree = TaskWorktree {
		slug: task_id.into(),
		branch: "loop/task-77".into(),
		worktree_git_root: PathBuf::from("/tmp/loop-worktrees/blocker-cancel"),
		worktree_crate_root: PathBuf::from("/tmp/loop-worktrees/blocker-cancel"),
		base_commit: "deadbeef".into(),
	};
	update_convoy_task(&convoy.id, task_id, |task| {
		task.branch = Some(worktree.branch.clone());
		task.commit_sha = Some("blocker-sha".into());
		task.worktree_git_root = Some(worktree.worktree_git_root.clone());
		task.artifact_summary = Some("keep me".into());
	});
	let escalation = record_escalation(EscalationInput {
		subagent_id: Some(77),
		convoy_id: Some(convoy.id.clone()),
		convoy_task_id: Some(task_id.into()),
		branch: Some(worktree.branch.clone()),
		summary: "blocked".into(),
		details: "needs a decision".into(),
		options: vec![],
	});
	assert_eq!(escalation.attempt, assignment.attempt);
	let before = escalations_for(&convoy.id).len();

	let note = finish_delegated_worker(
		77,
		Some(assignment),
		Some(worktree.clone()),
		WorkerOutcome::Cancelled,
		&env,
	)
	.await;
	assert!(note.contains("escalation"), "{note}");
	let task = task_of(&convoy.id);
	assert_eq!(task.status, ConvoyTaskStatus::Escalated);
	assert_eq!(task.subagent_id, Some(77));
	assert_eq!(task.artifact_summary.as_deref(), Some("keep me"));
	assert_eq!(task.branch.as_deref(), Some(worktree.branch.as_str()));
	assert_eq!(
		task.worktree_git_root.as_deref(),
		Some(worktree.worktree_git_root.as_path())
	);
	assert_eq!(escalations_for(&convoy.id).len(), before);
}

#[test]
fn stale_resolution_is_rejected_without_partial_mutation() {
	let task_id = "blocker-stale-resolve";
	let (convoy, assignment) = claimed_convoy(task_id);
	update_convoy_task(&convoy.id, task_id, |task| {
		task.branch = Some("loop/task-77".into());
		task.worktree_git_root =
			Some(PathBuf::from("/tmp/loop-worktrees/blocker-stale-resolve"));
	});
	let escalation = record_escalation(EscalationInput {
		subagent_id: Some(77),
		convoy_id: Some(convoy.id.clone()),
		convoy_task_id: Some(task_id.into()),
		branch: Some("loop/task-77".into()),
		summary: "blocked".into(),
		details: "details".into(),
		options: vec![],
	});
	assert_eq!(escalation.attempt, assignment.attempt);
	// A newer generation took over without resolving this record.
	update_convoy_task(&convoy.id, task_id, |task| task.attempt += 1);
	let before = task_of(&convoy.id);
	let history_len = get_convoy(&convoy.id).expect("convoy").history.len();

	let error = resolve_escalation(escalation.id, "stale decision", true).unwrap_err();
	assert!(error.to_string().contains("stale"), "{error}");
	let stored = list_escalations(false)
		.into_iter()
		.find(|record| record.id == escalation.id)
		.expect("escalation still recorded");
	assert!(!stored.resolved);
	assert!(stored.resolution.is_none());
	let after = task_of(&convoy.id);
	assert_eq!(after.status, before.status);
	assert_eq!(after.attempt, before.attempt);
	assert_eq!(after.prompt, before.prompt);
	assert_eq!(after.branch, before.branch);
	assert_eq!(after.worktree_git_root, before.worktree_git_root);
	assert_eq!(
		get_convoy(&convoy.id).expect("convoy").history.len(),
		history_len
	);
}

#[test]
fn resolution_requires_escalated_task_and_legacy_attempt_zero_is_scoped() {
	let task_id = "blocker-legacy";
	let (convoy, _assignment) = claimed_convoy(task_id);
	// No worker match: the legacy record has attempt 0 and does not flip task state.
	let escalation = record_escalation(EscalationInput {
		subagent_id: None,
		convoy_id: Some(convoy.id.clone()),
		convoy_task_id: Some(task_id.into()),
		branch: None,
		summary: "blocked".into(),
		details: "details".into(),
		options: vec![],
	});
	assert_eq!(escalation.attempt, 0);
	update_convoy_task(&convoy.id, task_id, |task| {
		task.status = ConvoyTaskStatus::Completed;
	});
	let error = resolve_escalation(escalation.id, "too late", true).unwrap_err();
	assert!(error.to_string().contains("not escalated"), "{error}");
	assert_eq!(task_of(&convoy.id).status, ConvoyTaskStatus::Completed);
	assert_eq!(task_of(&convoy.id).attempt, 1);
	assert!(
		!list_escalations(false)
			.iter()
			.any(|record| record.id == escalation.id && record.resolved)
	);

	// Attempt 0 has no generation to compare, but is safe while still Escalated.
	update_convoy_task(&convoy.id, task_id, |task| {
		task.status = ConvoyTaskStatus::Escalated;
	});
	let resolved = resolve_escalation(escalation.id, "okay", true).expect("legacy resolve");
	assert!(resolved.resolved);
	let task = task_of(&convoy.id);
	assert_eq!(task.status, ConvoyTaskStatus::Pending);
	assert_eq!(task.attempt, 2);
}

#[test]
fn already_resolved_escalation_cannot_be_resolved_twice() {
	let task_id = "blocker-twice";
	let (convoy, assignment) = claimed_convoy(task_id);
	let escalation = record_assignment_escalation(
		&assignment,
		77,
		None,
		"blocked".into(),
		"details".into(),
		vec![],
	)
	.expect("record");
	assert_eq!(escalation.attempt, assignment.attempt);
	let first = resolve_escalation(escalation.id, "first", true).expect("first resolve");
	assert!(first.resolved);
	assert_eq!(task_of(&convoy.id).attempt, assignment.attempt + 1);

	for resolution in ["second", "third"] {
		let error = resolve_escalation(escalation.id, resolution, true).unwrap_err();
		assert!(error.to_string().contains("already resolved"), "{error}");
	}
	let error = resolve_escalation(escalation.id, "no requeue", false).unwrap_err();
	assert!(error.to_string().contains("already resolved"), "{error}");
	let stored = list_escalations(false)
		.into_iter()
		.find(|record| record.id == escalation.id)
		.expect("escalation still recorded");
	assert_eq!(stored.resolution.as_deref(), Some("first"));
	assert_eq!(task_of(&convoy.id).attempt, assignment.attempt + 1);
	assert!(
		list_escalations(true)
			.iter()
			.all(|record| record.id != escalation.id)
	);
}

#[tokio::test]
async fn current_resolution_requeues_and_old_worker_stays_fenced() {
	let env = test_env();
	let task_id = "blocker-current";
	let (convoy, assignment) = claimed_convoy(task_id);
	let old_worktree = PathBuf::from("/tmp/loop-worktrees/blocker-current");
	update_convoy_task(&convoy.id, task_id, |task| {
		task.branch = Some("loop/task-77".into());
		task.commit_sha = Some("blocker-sha".into());
		task.worktree_git_root = Some(old_worktree);
		task.artifact_summary = Some("blocked notes".into());
	});
	let escalation = record_assignment_escalation(
		&assignment,
		77,
		Some("loop/task-77".into()),
		"blocked".into(),
		"details".into(),
		vec![],
	)
	.expect("record");
	assert_eq!(escalation.attempt, assignment.attempt);
	assert_eq!(escalations_for(&convoy.id).len(), 1);

	let resolved =
		resolve_escalation(escalation.id, "merge carefully", true).expect("resolve");
	assert!(resolved.resolved);
	assert_eq!(resolved.resolution.as_deref(), Some("merge carefully"));
	let task = task_of(&convoy.id);
	assert_eq!(task.status, ConvoyTaskStatus::Pending);
	assert_eq!(task.attempt, assignment.attempt + 1);
	assert!(task.subagent_id.is_none());
	assert!(task.branch.is_none());
	assert!(task.commit_sha.is_none());
	assert!(task.worktree_git_root.is_none());
	assert!(task.prompt.contains("merge carefully"));
	assert!(task.prompt.contains("loop/task-77"));
	let convoy_state = get_convoy(&convoy.id).expect("convoy");
	assert_eq!(convoy_state.history[0].attempt, assignment.attempt);
	assert_eq!(
		convoy_state.history[0].branch.as_deref(),
		Some("loop/task-77")
	);
	assert!(convoy_state.history[0].worktree_git_root.is_some());

	let stale_worktree = TaskWorktree {
		slug: task_id.into(),
		branch: "loop/task-77".into(),
		worktree_git_root: PathBuf::from("/tmp/loop-worktrees/blocker-current"),
		worktree_crate_root: PathBuf::from("/tmp/loop-worktrees/blocker-current"),
		base_commit: "deadbeef".into(),
	};
	let note = finish_delegated_worker(
		77,
		Some(assignment.clone()),
		Some(stale_worktree),
		WorkerOutcome::Completed("late".into()),
		&env,
	)
	.await;
	assert!(note.contains("stale"), "{note}");
	let task = task_of(&convoy.id);
	assert_eq!(task.status, ConvoyTaskStatus::Pending);
	assert_eq!(task.attempt, assignment.attempt + 1);
	assert_eq!(escalations_for(&convoy.id).len(), 1);
	let wave = claim_ready_wave(&convoy.id).expect("requeue claim");
	assert_eq!(wave[0].1.attempt, assignment.attempt + 2);
}

#[test]
fn escalation_record_attempt_defaults_to_zero_for_legacy_snapshots() {
	let record: EscalationRecord = serde_json::from_value(serde_json::json!({
		"id": 7,
		"subagent_id": 3,
		"convoy_id": "convoy-legacy",
		"convoy_task_id": "legacy",
		"branch": "loop/task-3",
		"summary": "blocked",
		"details": "details",
		"options": [],
		"resolved": false,
		"resolution": null,
		"created_at_secs": 1
	}))
	.expect("legacy escalation");
	assert_eq!(record.attempt, 0);
	assert_eq!(
		serde_json::to_value(&record).expect("serialize")["attempt"],
		0
	);
}

#[tokio::test]
async fn failure_after_blocker_does_not_stack_a_second_escalation() {
	let env = test_env();
	let task_id = "blocker-failed";
	let (convoy, assignment) = claimed_convoy(task_id);
	let worktree = TaskWorktree {
		slug: task_id.into(),
		branch: "loop/task-77".into(),
		worktree_git_root: PathBuf::from("/tmp/loop-worktrees/blocker-failed"),
		worktree_crate_root: PathBuf::from("/tmp/loop-worktrees/blocker-failed"),
		base_commit: "deadbeef".into(),
	};
	update_convoy_task(&convoy.id, task_id, |task| {
		task.branch = Some(worktree.branch.clone());
		task.worktree_git_root = Some(worktree.worktree_git_root.clone());
	});
	let escalation = record_escalation(EscalationInput {
		subagent_id: Some(77),
		convoy_id: Some(convoy.id.clone()),
		convoy_task_id: Some(task_id.into()),
		branch: Some(worktree.branch.clone()),
		summary: "blocked".into(),
		details: "details".into(),
		options: vec![],
	});
	assert_eq!(escalation.attempt, assignment.attempt);

	let note = finish_delegated_worker(
		77,
		Some(assignment),
		Some(worktree.clone()),
		WorkerOutcome::Failed("late failure".into()),
		&env,
	)
	.await;
	assert!(note.contains("escalation"), "{note}");
	let task = task_of(&convoy.id);
	assert_eq!(task.status, ConvoyTaskStatus::Escalated);
	assert_eq!(task.branch.as_deref(), Some(worktree.branch.as_str()));
	assert_eq!(
		task.worktree_git_root.as_deref(),
		Some(worktree.worktree_git_root.as_path())
	);
	let records = escalations_for(&convoy.id);
	assert_eq!(records.len(), 1);
	assert_eq!(records[0].id, escalation.id);
}

#[tokio::test]
async fn completion_stores_bounded_structured_summary_and_fences_stale_generation() {
	let env = test_env();
	let (convoy, current) = claimed_convoy("bounded-summary");
	let stale = ConvoyAssignment {
		attempt: 0,
		..current.clone()
	};
	let raw = format!(
		"Implemented the foundation.\n\n[[WORKER_RESULT]]\n```json\n{{\"status\":\"complete\",\"summary\":\"foundation complete\",\"findings\":[\"{}\"],\"changed_files\":[],\"verification\":\"{}\"}}\n```",
		"x".repeat(4000),
		"y".repeat(4000)
	);

	let stale_note = finish_delegated_worker(
		77,
		Some(stale),
		None,
		WorkerOutcome::Completed(raw.clone()),
		&env,
	)
	.await;
	assert!(stale_note.contains("stale"), "{stale_note}");
	assert!(task_of(&convoy.id).artifact_summary.is_none());

	let note =
		finish_delegated_worker(77, Some(current), None, WorkerOutcome::Completed(raw), &env)
			.await;
	assert!(!note.contains("stale"), "{note}");
	let task = task_of(&convoy.id);
	assert_eq!(task.status, ConvoyTaskStatus::Completed);
	let summary = task.artifact_summary.expect("bounded artifact summary");
	assert!(
		summary.chars().count() <= 1200,
		"{} chars",
		summary.chars().count()
	);
	assert!(summary.contains("foundation complete"));
	assert!(!summary.contains(&"x".repeat(400)));
	assert!(!summary.contains(&"y".repeat(400)));
}

#[tokio::test]
async fn structured_blocked_without_worktree_escalates_without_completion_or_report() {
	let env = test_env();
	let task_id = "blocked-structured-nowt";
	let (convoy, assignment) = claimed_convoy(task_id);
	assert!(escalations_for(&convoy.id).is_empty());
	let raw = format!(
		"Human prose stays.\n\n[[WORKER_RESULT]]\n```json\n{{\"status\":\"blocked\",\"summary\":\"needs a decision\",\"findings\":[\"{}\"],\"changed_files\":[],\"verification\":\"{}\"}}\n```",
		"f".repeat(600),
		"v".repeat(600)
	);

	let note = finish_delegated_worker(
		77,
		Some(assignment.clone()),
		None,
		WorkerOutcome::Completed(raw),
		&env,
	)
	.await;
	assert!(note.to_ascii_lowercase().contains("blocked"), "{note}");
	assert!(note.contains("escalation"), "{note}");

	let task = task_of(&convoy.id);
	assert_eq!(task.status, ConvoyTaskStatus::Escalated);
	assert_eq!(task.attempt, assignment.attempt);
	assert_eq!(task.subagent_id, Some(77));
	assert_eq!(task.artifact_summary, None, "no WorkerReport artifact");
	assert!(task.evidence.is_empty(), "no WorkerReport receipt");
	assert_eq!(task.branch, None);
	assert_eq!(task.commit_sha, None);

	let records = escalations_for(&convoy.id);
	assert_eq!(records.len(), 1, "exactly one worker-fenced escalation");
	let record = &records[0];
	assert_eq!(record.subagent_id, Some(77));
	assert_eq!(record.attempt, assignment.attempt);
	assert_eq!(record.branch, None);
	assert!(record.summary.contains("blocked"));
	assert!(record.details.contains("status: blocked"), "{record:?}");
	assert!(record.details.contains("needs a decision"));
	assert!(record.details.chars().count() <= 1024);
	assert!(!record.details.contains(&"f".repeat(100)));
	assert!(!record.details.contains(&"v".repeat(200)));
}

#[tokio::test]
async fn structured_blocked_with_worktree_preserves_git_artifacts_and_escalates() {
	let env = test_env();
	let task_id = "blocked-structured-wt";
	let (convoy, assignment) = claimed_convoy(task_id);
	let worktree = TaskWorktree {
		slug: task_id.into(),
		branch: "loop/task-blocked".into(),
		worktree_git_root: PathBuf::from("/tmp/loop-worktrees/blocked-structured"),
		worktree_crate_root: PathBuf::from("/tmp/loop-worktrees/blocked-structured"),
		base_commit: "deadbeef".into(),
	};
	let preserved_root = worktree.worktree_git_root.clone();
	update_convoy_task(&convoy.id, task_id, |task| {
		task.branch = Some(worktree.branch.clone());
		task.commit_sha = Some("pre-existing-sha".into());
		task.worktree_git_root = Some(preserved_root.clone());
		task.artifact_summary = Some("keep me".into());
	});
	let raw = format!(
		"[[WORKER_RESULT]]\n```json\n{{\"status\":\"blocked\",\"summary\":\"needs review\",\"findings\":[\"{}\"],\"verification\":\"{}\"}}\n```",
		"g".repeat(600),
		"w".repeat(600)
	);

	let note = finish_delegated_worker(
		77,
		Some(assignment.clone()),
		Some(worktree),
		WorkerOutcome::Completed(raw),
		&env,
	)
	.await;
	assert!(note.contains("blocked"), "{note}");
	assert!(note.contains("preserved"), "{note}");

	let task = task_of(&convoy.id);
	assert_eq!(task.status, ConvoyTaskStatus::Escalated);
	assert_eq!(task.attempt, assignment.attempt);
	assert_eq!(task.subagent_id, Some(77));
	assert_eq!(task.branch.as_deref(), Some("loop/task-blocked"));
	assert_eq!(task.commit_sha.as_deref(), Some("pre-existing-sha"));
	assert_eq!(
		task.worktree_git_root.as_deref(),
		Some(preserved_root.as_path())
	);
	assert_eq!(task.artifact_summary.as_deref(), Some("keep me"));
	assert!(task.evidence.is_empty(), "no WorkerReport receipt");

	let records = escalations_for(&convoy.id);
	assert_eq!(records.len(), 1);
	assert_eq!(records[0].branch.as_deref(), Some("loop/task-blocked"));
	assert_eq!(records[0].subagent_id, Some(77));
	assert!(records[0].details.contains("status: blocked"));
	assert!(records[0].details.contains("needs review"));
	assert!(records[0].details.chars().count() <= 1024);
}
