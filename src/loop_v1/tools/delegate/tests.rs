//! Tests for subagent specs, registry/control plumbing, launch preparation, and tool schema.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use futures::FutureExt;
use rig::tool::{Tool, ToolContext};
use serde_json::json;
use tokio::sync::{mpsc, watch};

use crate::loop_v1::{
	budget::{BudgetConfig, DEFAULT_SUBAGENT_MAX_TURNS, SharedBudget},
	model::{ModelSpec, TurnUsageSummary},
	session::{SessionScope, with_session_scope},
	swarm::{
		SwarmConfig, SwarmRole, contract::AutonomyEnvelope, tool_exposure::TaskToolPolicy,
		worktree::TaskWorktree,
	},
	tools::workspace::{
		SwarmTaskContext, WORKSPACE_ROOT, current_interactive_session,
		with_interactive_session, with_task_workspace,
	},
};

use super::control::{SUBAGENT_HANDLES, SubagentControlHandle};
use super::finish::finish_subagent;
use super::shutdown::{SUBAGENT_TASKS, shutdown_subagents, track_background_task};
use super::spec::{
	discard_unspawned_subagent, prepare_subagent, prepare_subagent_launch,
	resolve_subagent_model, resolve_subagent_usage_limits, test_spawn_calls,
	use_auto_worktree,
};
use super::state::{
	ACTIVE_SUBAGENTS, NEXT_TASK_ID, QUEUED_SUBAGENTS, SUBAGENT_EVENT_TX, SUBAGENT_RECORDS,
	interactive_session_for_task, session_subagent_counts,
	terminal_background_ids_for_session,
};

use super::COUNTER_TEST_LOCK;
use super::{
	DelegateTask, DelegateTaskArgs, SubagentNotification, SubagentRecord, SubagentSpec,
	WorkerOutcome,
};
use super::{
	active_subagent_count, cancel_all_subagents, cancel_subagent, completed_subagent_count,
	failed_subagent_count, get_subagent_record, list_subagent_records, queued_subagent_count,
	steer_subagent, subscribe_subagent_events,
};

fn make_record(id: usize, status: &str) -> SubagentRecord {
	SubagentRecord {
		id,
		role: "research".to_string(),
		model: "cheap".to_string(),
		prompt: "counter test".to_string(),
		status: status.to_string(),
		background: false,
		interactive_session: None,
		elapsed_ms: 0,
		turns_used: 0,
		max_turns: DEFAULT_SUBAGENT_MAX_TURNS,
		tokens_used: 0,
		prompt_tokens: None,
		completion_tokens: None,
		cached_tokens: 0,
		cost_usd: 0.0,
		cost_reported: false,
		retries: 0,
		budget_exhausted: None,
		result: None,
		structured: None,
		error: None,
		steering_notes: Vec::new(),
		owns: Vec::new(),
		reads: Vec::new(),
		branch: None,
		worktree: None,
		base_revision: None,
		head_revision: None,
		changed_files: Vec::new(),
		off_scope_files: Vec::new(),
		diff_stat: None,
		verification: Default::default(),
		landed_revision: None,
		required_tools: Vec::new(),
	}
}

fn drop_record(id: usize) {
	if let Ok(mut records) = SUBAGENT_RECORDS.write() {
		records.retain(|r| r.id != id);
	}
}

#[test]
fn subagent_spec_defaults_and_deserializes() {
	let json = r#"{"task": "inspect symbols", "role": "research", "max_turns": 8}"#;
	let parsed: DelegateTaskArgs = serde_json::from_str(json).unwrap();
	assert_eq!(parsed.task.as_deref(), Some("inspect symbols"));
	assert_eq!(parsed.role.as_deref(), Some("research"));
	assert_eq!(parsed.max_turns, Some(8));
}

#[test]
fn batch_tasks_deserialize_correctly() {
	let json = r#"{
		"tasks": [
			{"prompt": "task 1", "role": "research"},
			{"prompt": "task 2", "role": "engineer", "max_turns": 10}
		],
		"background": true
	}"#;
	let parsed: DelegateTaskArgs = serde_json::from_str(json).unwrap();
	assert!(parsed.tasks.is_some());
	assert_eq!(parsed.background, Some(true));
	let list = parsed.tasks.unwrap();
	assert_eq!(list.len(), 2);
	assert_eq!(list[0].role.as_deref(), Some("research"));
	assert_eq!(list[1].role.as_deref(), Some("engineer"));
	assert_eq!(list[1].max_turns, Some(10));
}

#[test]
fn subagent_tracker_records_active_and_history() {
	let _guard = COUNTER_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());

	let initial_active = active_subagent_count();
	let initial_len = list_subagent_records().len();

	// Record a simulated subagent execution
	ACTIVE_SUBAGENTS.fetch_add(1, Ordering::SeqCst);
	assert_eq!(active_subagent_count(), initial_active + 1);

	let task_id = NEXT_TASK_ID.fetch_add(1, Ordering::Relaxed);
	if let Ok(mut records) = SUBAGENT_RECORDS.write() {
		records.push(SubagentRecord {
			id: task_id,
			role: "research".to_string(),
			model: "cheap".to_string(),
			prompt: "find usages of AstQuery".to_string(),
			status: "active".to_string(),
			background: false,
			interactive_session: None,
			elapsed_ms: 0,
			turns_used: 0,
			max_turns: DEFAULT_SUBAGENT_MAX_TURNS,
			tokens_used: 0,
			prompt_tokens: None,
			completion_tokens: None,
			cached_tokens: 0,
			cost_usd: 0.0,
			cost_reported: false,
			retries: 0,
			budget_exhausted: None,
			result: None,
			structured: None,
			error: None,
			steering_notes: Vec::new(),
			owns: Vec::new(),
			reads: Vec::new(),
			branch: None,
			worktree: None,
			base_revision: None,
			head_revision: None,
			changed_files: Vec::new(),
			off_scope_files: Vec::new(),
			diff_stat: None,
			required_tools: Vec::new(),
			verification: Default::default(),
			landed_revision: None,
		});
	}

	ACTIVE_SUBAGENTS.fetch_sub(1, Ordering::SeqCst);
	assert_eq!(active_subagent_count(), initial_active);

	if let Ok(mut records) = SUBAGENT_RECORDS.write()
		&& let Some(r) = records.iter_mut().rev().find(|r| r.id == task_id)
	{
		r.status = "completed".to_string();
		r.elapsed_ms = 420;
		r.result = Some("found 3 usages".to_string());
	}

	let records = list_subagent_records();
	assert_eq!(records.len(), initial_len + 1);
	let last = records.last().unwrap();
	assert_eq!(last.status, "completed");
	assert_eq!(last.role, "research");
	assert_eq!(last.elapsed_ms, 420);
	assert_eq!(last.result.as_deref(), Some("found 3 usages"));

	let rec = get_subagent_record(task_id);
	assert!(rec.is_some());
	assert_eq!(rec.unwrap().id, task_id);
}

#[test]
fn terminal_background_ids_select_only_finished_background_records() {
	let _guard = COUNTER_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
	let ids = [
		(2_910_001, "completed", true),
		(2_910_002, "failed", true),
		(2_910_003, "cancelled", true),
		(2_910_004, "running", true),
		(2_910_005, "queued", true),
		(2_910_006, "completed", false),
	];
	if let Ok(mut records) = SUBAGENT_RECORDS.write() {
		for (id, status, background) in ids {
			let mut record = make_record(id, status);
			record.background = background;
			records.push(record);
		}
	}

	let synced = SubagentRecord::terminal_background_ids();
	assert_eq!(
		synced,
		vec![2_910_001, 2_910_002, 2_910_003],
		"only terminal background workers should be resynced"
	);

	for (id, _, _) in ids {
		drop_record(id);
	}
}

#[test]
fn session_scoped_registry_helpers_exclude_legacy_and_other_sessions() {
	let _guard = COUNTER_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
	let records = [
		(2_920_001, "completed", true, Some(11)),
		(2_920_002, "failed", true, Some(11)),
		(2_920_003, "running", false, Some(11)),
		(2_920_004, "queued", false, Some(11)),
		(2_920_005, "completed", false, Some(11)),
		(2_920_006, "completed", true, Some(12)),
		(2_920_007, "completed", true, None),
	];
	if let Ok(mut registry) = SUBAGENT_RECORDS.write() {
		for (id, status, background, session) in records {
			let mut record = make_record(id, status);
			record.background = background;
			record.interactive_session = session;
			registry.push(record);
		}
	}

	assert_eq!(interactive_session_for_task(2_920_001), Some(11));
	assert_eq!(interactive_session_for_task(2_920_007), None);
	assert_eq!(interactive_session_for_task(usize::MAX), None);
	assert_eq!(
		terminal_background_ids_for_session(11),
		vec![2_920_001, 2_920_002],
		"only this session's terminal background workers qualify"
	);
	assert_eq!(
		SubagentRecord::terminal_background_ids_for_session(11),
		vec![2_920_001, 2_920_002]
	);
	assert_eq!(terminal_background_ids_for_session(12), vec![2_920_006]);
	assert_eq!(session_subagent_counts(11), (1, 1, 2));
	assert_eq!(session_subagent_counts(12), (0, 0, 1));
	assert!(SubagentRecord::terminal_background_ids().contains(&2_920_007));

	for (id, _, _, _) in records {
		drop_record(id);
	}
}

#[tokio::test]
#[allow(
	clippy::await_holding_lock,
	reason = "serializes test access to shared globals across in-memory futures"
)]
async fn prepared_subagent_captures_interactive_session_at_registration() {
	let _guard = COUNTER_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
	let (task_id, recorded) = with_interactive_session(31, async {
		let prepared = prepare_subagent_launch(
			SubagentSpec {
				prompt: "session scoped scout".to_string(),
				role: Some("research".to_string()),
				..Default::default()
			},
			false,
		)
		.expect("prepared scoped scout");
		let record = get_subagent_record(prepared.task_id).expect("queued record");
		(prepared.task_id, record.interactive_session)
	})
	.await;

	assert_eq!(recorded, Some(31));
	assert_eq!(interactive_session_for_task(task_id), Some(31));
	assert_eq!(current_interactive_session(), None);
	QUEUED_SUBAGENTS.fetch_sub(1, Ordering::SeqCst);
	finish_subagent(task_id, WorkerOutcome::Cancelled, 0, false);
}

#[test]
fn subagent_args_deserialize_lifecycle_actions() {
	let raw = serde_json::json!({
		"action": "steer",
		"task_id": 42,
		"directive": "focus on cargo.rs"
	});
	let args: DelegateTaskArgs = serde_json::from_value(raw).unwrap();
	assert_eq!(args.action.as_deref(), Some("steer"));
	assert_eq!(args.task_id, Some(42));
	assert_eq!(args.directive.as_deref(), Some("focus on cargo.rs"));
}

#[tokio::test]
async fn subagent_cancellation_mechanism_signals_active_workers() {
	let (cancel_tx, mut cancel_rx) = watch::channel(false);
	let (steer_tx, _steer_rx) = mpsc::unbounded_channel();
	let test_id = 9999;
	if let Ok(mut map) = SUBAGENT_HANDLES.write() {
		map.push((
			test_id,
			SubagentControlHandle {
				cancel_tx,
				steer_tx,
			},
		));
	}

	assert!(!*cancel_rx.borrow());
	let cancelled = cancel_subagent(test_id);
	assert!(cancelled);
	assert!(*cancel_rx.borrow_and_update());

	if let Ok(mut map) = SUBAGENT_HANDLES.write() {
		map.retain(|(id, _)| *id != test_id);
	}
}

#[tokio::test]
async fn subagent_steering_mechanism_transmits_directive() {
	let (cancel_tx, _cancel_rx) = watch::channel(false);
	let (steer_tx, mut steer_rx) = mpsc::unbounded_channel();
	let test_id = 8888;
	if let Ok(mut map) = SUBAGENT_HANDLES.write() {
		map.push((
			test_id,
			SubagentControlHandle {
				cancel_tx,
				steer_tx,
			},
		));
	}

	let res = steer_subagent(test_id, "check src/tui.rs");
	assert!(res.is_ok());
	assert_eq!(steer_rx.recv().await.as_deref(), Some("check src/tui.rs"));

	if let Ok(mut map) = SUBAGENT_HANDLES.write() {
		map.retain(|(id, _)| *id != test_id);
	}
}

#[tokio::test]
async fn subagent_notification_broadcasts_events() {
	let mut sub = subscribe_subagent_events();
	let target_id = 910_100;
	let _ = SUBAGENT_EVENT_TX.send(SubagentNotification::Queued {
		id: target_id,
		role: "research".to_string(),
		model: "cheap".to_string(),
	});

	let found_role = tokio::time::timeout(std::time::Duration::from_secs(1), async {
		loop {
			if let Ok(SubagentNotification::Queued { id, role, .. }) = sub.recv().await
				&& id == target_id
			{
				break role;
			}
		}
	})
	.await
	.expect("expected matching Queued notification");
	assert_eq!(found_role, "research");
}

#[test]
fn steer_on_finished_or_unknown_subagent_fails_gracefully() {
	assert!(steer_subagent(999999, "do something").is_err());
}

#[tokio::test]
async fn cancel_all_subagents_signals_all_handles() {
	let (tx1, mut rx1) = watch::channel(false);
	let (tx2, mut rx2) = watch::channel(false);
	let (stx1, _srx1) = mpsc::unbounded_channel();
	let (stx2, _srx2) = mpsc::unbounded_channel();
	let id1 = 7771;
	let id2 = 7772;
	if let Ok(mut map) = SUBAGENT_HANDLES.write() {
		map.push((
			id1,
			SubagentControlHandle {
				cancel_tx: tx1,
				steer_tx: stx1,
			},
		));
		map.push((
			id2,
			SubagentControlHandle {
				cancel_tx: tx2,
				steer_tx: stx2,
			},
		));
	}

	let cancelled_count = cancel_all_subagents();
	assert!(cancelled_count >= 2);
	assert!(*rx1.borrow_and_update());
	assert!(*rx2.borrow_and_update());

	if let Ok(mut map) = SUBAGENT_HANDLES.write() {
		map.retain(|(id, _)| *id != id1 && *id != id2);
	}
}

#[test]
fn child_model_resolution_preserves_configured_role_defaults_and_overrides() {
	let config = SwarmConfig {
		worker_model: ModelSpec::Custom("acme/worker".to_string()),
		lead_model: ModelSpec::Hy4,
		..SwarmConfig::default()
	};
	for role in [SwarmRole::Research, SwarmRole::Polecat] {
		for omitted in [None, Some(""), Some("   ")] {
			assert_eq!(
				resolve_subagent_model(omitted, role, &config).unwrap(),
				config.worker_model
			);
		}
	}
	for role in [SwarmRole::ConvoyLead, SwarmRole::RigLead] {
		assert_eq!(
			resolve_subagent_model(None, role, &config).unwrap(),
			ModelSpec::Hy4
		);
	}
	assert_eq!(
		resolve_subagent_model(Some(" kimi "), SwarmRole::Research, &config).unwrap(),
		ModelSpec::Kimi
	);
}

#[test]
fn child_usage_caps_prefer_task_overrides_then_subagent_defaults() {
	let config = BudgetConfig {
		subagent_max_tokens: Some(100_000),
		subagent_max_cost_usd: Some(0.5),
		..BudgetConfig::default()
	};
	let defaults =
		resolve_subagent_usage_limits(250, None, None, SwarmRole::Research, &config);
	assert_eq!(defaults.max_turns, 250);
	assert_eq!(defaults.max_tokens, Some(100_000));
	assert_eq!(defaults.max_cost_usd, Some(0.5));

	let overrides = resolve_subagent_usage_limits(
		250,
		Some(250_000),
		Some(1.25),
		SwarmRole::Research,
		&config,
	);
	assert_eq!(overrides.max_tokens, Some(250_000));
	assert_eq!(overrides.max_cost_usd, Some(1.25));

	let invalid_overrides =
		resolve_subagent_usage_limits(250, Some(0), Some(-1.0), SwarmRole::Research, &config);
	assert_eq!(invalid_overrides.max_tokens, Some(100_000));
	assert_eq!(invalid_overrides.max_cost_usd, Some(0.5));

	let unlimited = resolve_subagent_usage_limits(
		40,
		None,
		None,
		SwarmRole::Research,
		&BudgetConfig::default(),
	);
	assert_eq!(unlimited.max_tokens, Some(250_000));
	assert_eq!(unlimited.max_cost_usd, None);
}

#[test]
fn prepare_subagent_supports_hundreds_of_turns_and_budget_caps() {
	let _guard = COUNTER_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());

	let prepared = prepare_subagent_launch(
		SubagentSpec {
			prompt: "deep codebase audit".to_string(),
			role: Some("research".to_string()),
			model: Some("glm".to_string()),
			max_turns: Some(250),
			max_tokens: Some(400_000),
			max_cost_usd: Some(1.25),
			worktree: None,
			owns: None,
			reads: None,
			convoy_assignment: None,
			autonomy: None,
			tool_policy: None,
			required_tools: Vec::new(),
			..Default::default()
		},
		false,
	)
	.unwrap();
	assert_eq!(prepared.limits.max_turns, 250);
	assert_eq!(prepared.limits.max_tokens, Some(400_000));
	assert_eq!(prepared.limits.max_cost_usd, Some(1.25));
	QUEUED_SUBAGENTS.fetch_sub(1, Ordering::SeqCst);
	// The runner owns the terminal transition for this fixture, as in production.
	finish_subagent(prepared.task_id, WorkerOutcome::Cancelled, 0, false);
}

#[test]
fn worktree_routing_uses_role_predicate() {
	assert!(use_auto_worktree(SwarmRole::Polecat, None, true));
	assert!(!use_auto_worktree(SwarmRole::Polecat, None, false));
	assert!(use_auto_worktree(SwarmRole::Polecat, Some(true), false));
	assert!(!use_auto_worktree(SwarmRole::Polecat, Some(false), true));
	for role in [
		SwarmRole::Research,
		SwarmRole::ConvoyLead,
		SwarmRole::RigLead,
	] {
		assert!(
			!use_auto_worktree(role, None, true),
			"{role:?} must not get a worktree"
		);
		assert!(
			!use_auto_worktree(role, Some(true), true),
			"{role:?} must not get a worktree"
		);
	}
}

#[test]
fn prepare_subagent_rejects_unknown_role() {
	let err = prepare_subagent_launch(
		SubagentSpec {
			prompt: "inspect symbols".to_string(),
			role: Some("enginer".to_string()),
			..SubagentSpec::default()
		},
		false,
	)
	.err()
	.expect("typo must not fall back to research");
	assert!(err.to_string().contains("unknown subagent role"));
}

#[test]
fn delegate_schema_exposes_canonical_roles() {
	let schema = DelegateTask.parameters();
	let roles = schema["properties"]["role"]["enum"]
		.as_array()
		.expect("role enum");
	for role in [
		"research",
		"polecat",
		"engineer",
		"convoy_lead",
		"rig_lead",
		"analyst",
		"osint",
		"quant",
		"defense",
		"cyber",
		"drone",
		"manufacturing",
		"hardware",
		"geopolitics",
		"legal",
		"cfo",
	] {
		assert!(roles.contains(&json!(role)), "schema missing {role}");
	}
}
#[test]
fn cancel_signal_is_idempotent_without_terminal_side_effects() {
	let _guard = COUNTER_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
	let id = 1_910_001;
	let (cancel_tx, mut cancel_rx) = watch::channel(false);
	let (steer_tx, _steer_rx) = mpsc::unbounded_channel();
	if let Ok(mut handles) = SUBAGENT_HANDLES.write() {
		handles.push((
			id,
			SubagentControlHandle {
				cancel_tx,
				steer_tx,
			},
		));
	}
	if let Ok(mut records) = SUBAGENT_RECORDS.write() {
		// Non-visual status: the TUI live-preview test scans global records for
		// running/queued entries, so fixtures must not occupy those states.
		records.push(make_record(id, "waiting"));
	}
	QUEUED_SUBAGENTS.fetch_add(1, Ordering::SeqCst);
	let queued_before = queued_subagent_count();
	let mut events = subscribe_subagent_events();

	assert!(cancel_subagent(id));
	assert!(cancel_subagent(id));
	assert!(cancel_all_subagents() >= 1);
	assert!(*cancel_rx.borrow_and_update());

	assert_eq!(queued_subagent_count(), queued_before);
	assert_eq!(
		get_subagent_record(id).map(|record| record.status),
		Some("waiting".to_string()),
		"control signals must leave record transitions to the runner"
	);
	while let Ok(notification) = events.try_recv() {
		assert!(
			!matches!(notification, SubagentNotification::Cancelled { id: event_id, .. } if event_id == id),
			"cancel control must not emit terminal notifications"
		);
	}

	if let Ok(mut handles) = SUBAGENT_HANDLES.write() {
		handles.retain(|(handle_id, _)| *handle_id != id);
	}
	drop_record(id);
	QUEUED_SUBAGENTS.fetch_sub(1, Ordering::SeqCst);
}

#[test]
fn finish_subagent_publishes_terminal_transition_once() {
	let _guard = COUNTER_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
	let id = 1_910_002;
	if let Ok(mut records) = SUBAGENT_RECORDS.write() {
		records.push(make_record(id, "active"));
	}
	let completed_before = completed_subagent_count();
	let failed_before = failed_subagent_count();
	let mut events = subscribe_subagent_events();

	finish_subagent(id, WorkerOutcome::Cancelled, 17, true);
	finish_subagent(
		id,
		WorkerOutcome::Completed("late result".into()),
		99,
		false,
	);
	finish_subagent(id, WorkerOutcome::Failed("late failure".into()), 123, false);

	let record = get_subagent_record(id).expect("record must exist");
	assert_eq!(record.status, "cancelled");
	assert_eq!(record.elapsed_ms, 17);
	assert_eq!(completed_subagent_count(), completed_before);
	assert_eq!(failed_subagent_count(), failed_before);

	let mut cancellations = 0;
	while let Ok(notification) = events.try_recv() {
		if let SubagentNotification::Cancelled {
			id: event_id,
			elapsed_ms,
			background,
		} = notification
			&& event_id == id
		{
			cancellations += 1;
			assert_eq!(elapsed_ms, 17);
			assert!(
				background,
				"background cancellations must carry wakeup context"
			);
		}
	}
	assert_eq!(
		cancellations, 1,
		"terminal notification must be emitted once"
	);
	drop_record(id);
}

#[test]
fn typed_failure_with_cancel_text_is_not_classified_as_cancellation() {
	let _guard = COUNTER_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
	let id = 1_910_003;
	if let Ok(mut records) = SUBAGENT_RECORDS.write() {
		records.push(make_record(id, "active"));
	}
	let failed_before = failed_subagent_count();
	let mut events = subscribe_subagent_events();

	finish_subagent(
		id,
		WorkerOutcome::Failed("subagent was cancelled by a failed tool".into()),
		42,
		false,
	);

	let record = get_subagent_record(id).expect("record must exist");
	assert_eq!(record.status, "failed");
	assert_eq!(failed_subagent_count(), failed_before + 1);
	while let Ok(notification) = events.try_recv() {
		assert!(
			!matches!(notification, SubagentNotification::Cancelled { id: event_id, .. } if event_id == id),
			"failure text must never be classified as cancellation"
		);
	}
	drop_record(id);
}

#[tokio::test]
async fn shutdown_subagents_signals_and_drains_spawned_tasks() {
	let id = 1_910_004;
	let (cancel_tx, cancel_rx) = watch::channel(false);
	let (steer_tx, _steer_rx) = mpsc::unbounded_channel();
	let finished = Arc::new(AtomicBool::new(false));
	let task_finished = Arc::clone(&finished);
	let handle = tokio::spawn(async move {
		let mut cancel_rx = cancel_rx;
		if cancel_rx.changed().await.is_ok() && *cancel_rx.borrow() {
			task_finished.store(true, Ordering::SeqCst);
		}
	});

	if let Ok(mut handles) = SUBAGENT_HANDLES.write() {
		handles.push((
			id,
			SubagentControlHandle {
				cancel_tx,
				steer_tx,
			},
		));
	}
	track_background_task(id, handle);

	let shutdown = shutdown_subagents(std::time::Duration::from_millis(500)).await;
	assert!(shutdown.signalled >= 1);
	assert!(shutdown.drained >= 1);
	assert!(
		finished.load(Ordering::SeqCst),
		"shutdown must signal and await the retained worker"
	);

	if let Ok(mut handles) = SUBAGENT_HANDLES.write() {
		handles.retain(|(handle_id, _)| *handle_id != id);
	}
	if let Ok(mut tasks) = SUBAGENT_TASKS.write() {
		tasks.retain(|(task_id, _)| *task_id != id);
	}
}

#[test]
fn discarded_unspawned_launch_publishes_one_terminal_failure_and_releases_slot() {
	let _guard = COUNTER_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
	let queued_before = queued_subagent_count();
	let failed_before = failed_subagent_count();
	let mut events = subscribe_subagent_events();
	let mut launch = prepare_subagent(
		SubagentSpec {
			prompt: "discard before spawn".to_string(),
			role: Some("research".to_string()),
			model: Some("glm".to_string()),
			..SubagentSpec::default()
		},
		true,
	)
	.unwrap();
	let id = launch.task_id;
	// Simulate a prepared isolated worker: its branch/worktree must survive the discard.
	launch.prepared.task_worktree = Some(TaskWorktree {
		slug: "discard-task".to_string(),
		branch: "loop/task-discard".to_string(),
		worktree_git_root: PathBuf::from("/tmp/loop-worktrees/discard"),
		worktree_crate_root: PathBuf::from("/tmp/loop-worktrees/discard/crate"),
		base_commit: "deadbeef".to_string(),
	});
	assert!(get_subagent_record(id).is_some());
	assert_eq!(queued_subagent_count(), queued_before + 1);

	let note = discard_unspawned_subagent(launch, "stale claim");
	assert!(note.contains("stale claim"), "{note}");
	assert!(note.contains("loop/task-discard"), "{note}");
	assert!(note.contains("/tmp/loop-worktrees/discard/crate"), "{note}");
	assert!(
		get_subagent_record(id).is_none(),
		"unspawned worker record must be removed"
	);
	assert_eq!(queued_subagent_count(), queued_before);
	assert_eq!(failed_subagent_count(), failed_before + 1);
	assert!(
		!SUBAGENT_HANDLES
			.read()
			.expect("handles lock")
			.iter()
			.any(|(handle_id, _)| *handle_id == id),
		"control handle must be released"
	);

	let mut terminal = None;
	while let Ok(event) = events.try_recv() {
		if let SubagentNotification::Failed {
			id: failed_id,
			error,
			background,
			..
		} = event
			&& failed_id == id
		{
			terminal = Some((error, background));
		}
	}
	let (error, background) = terminal.expect("terminal failure notification");
	assert!(background, "background launch must stay background");
	assert!(error.contains("stale claim"), "{error}");

	// The record is gone, so a late runner/finish callback cannot double count or re-notify.
	finish_subagent(id, WorkerOutcome::Failed("late callback".into()), 0, true);
	assert_eq!(failed_subagent_count(), failed_before + 1);
}

/// The tool boundary must reproduce the registry gate even if a caller invokes it directly.
#[tokio::test]
async fn max_depth_direct_delegate_call_fails_before_spawning() {
	let _guard = COUNTER_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
	let spawns_before = test_spawn_calls();
	let queued_before = queued_subagent_count();

	// The depth gate rejects synchronously before any spawn or yield, so the counter lock
	// can stay held across the entire tool call without an await point.
	let err = with_task_workspace(SwarmTaskContext::new_root(3, 3), async {
		DelegateTask
			.call(
				&mut ToolContext::new(),
				DelegateTaskArgs {
					task: Some("spawn a worker at the depth ceiling".into()),
					role: Some("polecat".into()),
					..DelegateTaskArgs::default()
				},
			)
			.await
	})
	.now_or_never()
	.expect("depth gate must reject without yielding")
	.expect_err("direct delegation at max depth must be rejected");

	assert!(
		err.to_string().contains("cannot delegate at depth 3/3"),
		"unexpected error: {err}"
	);
	assert_eq!(
		test_spawn_calls(),
		spawns_before,
		"no worker may be spawned"
	);
	assert_eq!(
		queued_subagent_count(),
		queued_before,
		"no worker may be queued"
	);
}

#[tokio::test]
async fn below_depth_and_root_delegate_calls_pass_the_orchestration_gate() {
	// Empty args reach argument validation (or env loading) but never the depth gate.
	for ctx in [None, Some(SwarmTaskContext::new_root(2, 3))] {
		let err = match ctx {
			Some(ctx) => {
				with_task_workspace(ctx, async {
					DelegateTask
						.call(&mut ToolContext::new(), DelegateTaskArgs::default())
						.await
						.err()
				})
				.await
			}
			None => DelegateTask
				.call(&mut ToolContext::new(), DelegateTaskArgs::default())
				.await
				.err(),
		};
		assert!(
			!err.as_ref()
				.is_some_and(|e| e.to_string().contains("cannot delegate at depth")),
			"allowed caller was rejected by the depth gate: {err:?}"
		);
	}
}

#[test]
fn delegate_schema_exposes_scope_and_report_fields_for_single_and_batch() {
	let schema = <DelegateTask as rig::tool::Tool>::parameters(&DelegateTask);
	let props = &schema["properties"];
	assert_eq!(props["owns"]["type"], "array");
	assert_eq!(props["owns"]["items"]["type"], "string");
	assert_eq!(props["reads"]["type"], "array");
	assert_eq!(props["reads"]["items"]["type"], "string");
	assert_eq!(props["json_output"]["type"], "boolean");
	assert_eq!(props["summary_only"]["type"], "boolean");

	let batch_props = &props["tasks"]["items"]["properties"];
	assert_eq!(batch_props["owns"]["type"], "array");
	assert_eq!(batch_props["owns"]["items"]["type"], "string");
	assert_eq!(batch_props["reads"]["type"], "array");
	assert_eq!(batch_props["reads"]["items"]["type"], "string");

	let parsed: DelegateTaskArgs = serde_json::from_str(
		r#"{
			"task": "edit module",
			"owns": ["src/a.rs"],
			"reads": ["src/b.rs"],
			"json_output": true,
			"summary_only": true,
			"tasks": [
				{"prompt": "sub 1", "owns": ["src/x.rs"], "reads": ["src/y.rs"]}
			]
		}"#,
	)
	.expect("deserialize args");
	assert_eq!(parsed.owns, Some(vec!["src/a.rs".to_string()]));
	assert_eq!(parsed.reads, Some(vec!["src/b.rs".to_string()]));
	assert_eq!(parsed.json_output, Some(true));
	assert_eq!(parsed.summary_only, Some(true));
	let first = &parsed.tasks.unwrap()[0];
	assert_eq!(first.owns, Some(vec!["src/x.rs".to_string()]));
	assert_eq!(first.reads, Some(vec!["src/y.rs".to_string()]));

	// Legacy SubagentRecord JSON without new fields deserializes cleanly via serde defaults.
	let legacy_record: SubagentRecord = serde_json::from_str(
		r#"{
			"id": 99,
			"role": "polecat",
			"model": "cheap",
			"prompt": "legacy prompt",
			"status": "completed",
			"elapsed_ms": 500
		}"#,
	)
	.expect("legacy record deserializes");
	assert_eq!(legacy_record.cached_tokens, 0);
	assert_eq!(legacy_record.retries, 0);
	assert!(legacy_record.owns.is_empty());
	assert!(legacy_record.reads.is_empty());
	assert!(legacy_record.base_revision.is_none());
	assert!(legacy_record.head_revision.is_none());
	assert!(legacy_record.changed_files.is_empty());
	assert!(legacy_record.off_scope_files.is_empty());
	assert!(legacy_record.diff_stat.is_none());
}

#[test]
fn prepare_subagent_rejects_overlapping_explicit_owns_and_batch_conflicts() {
	let _guard = COUNTER_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());

	// Intra-batch overlap rejected before any worktree creation.
	let err = super::spec::prevalidate_batch_specs(&[
		SubagentSpec {
			prompt: "worker 1".into(),
			role: Some("engineer".into()),
			owns: Some(vec!["src/loop_v1/tools".into()]),
			worktree: Some(true),
			..SubagentSpec::default()
		},
		SubagentSpec {
			prompt: "worker 2".into(),
			role: Some("engineer".into()),
			owns: Some(vec!["src/loop_v1/tools/workspace.rs".into()]),
			worktree: Some(true),
			..SubagentSpec::default()
		},
	])
	.expect_err("intra-batch overlap must fail");
	assert!(err.to_string().contains("scope conflict"));

	// Disjoint explicit owns pass prevalidation.
	super::spec::prevalidate_batch_specs(&[
		SubagentSpec {
			prompt: "worker 1".into(),
			role: Some("engineer".into()),
			owns: Some(vec!["src/loop_v1/tools/workspace.rs".into()]),
			worktree: Some(true),
			..SubagentSpec::default()
		},
		SubagentSpec {
			prompt: "worker 2".into(),
			role: Some("engineer".into()),
			owns: Some(vec!["src/loop_v1/tools/refactor.rs".into()]),
			worktree: Some(true),
			..SubagentSpec::default()
		},
	])
	.expect("disjoint owns should pass");

	// Active/queued mutating worker holds explicit `owns` reservation until discarded/finished.
	let active_launch = prepare_subagent(
		SubagentSpec {
			prompt: "active host worker".into(),
			role: Some("engineer".into()),
			worktree: Some(false),
			owns: Some(vec!["src/loop_v1/tools/delegate/**".into()]),
			..SubagentSpec::default()
		},
		false,
	)
	.expect("prepare active mutating worker");
	let active_id = active_launch.task_id;

	// Overlapping mutating worker (even requesting worktree=true) is rejected before launch!
	let overlap_err = match prepare_subagent(
		SubagentSpec {
			prompt: "conflicting worktree worker".into(),
			role: Some("engineer".into()),
			worktree: Some(true),
			owns: Some(vec!["src/loop_v1/tools/delegate/spec.rs".into()]),
			..SubagentSpec::default()
		},
		false,
	) {
		Ok(unexpected) => {
			discard_unspawned_subagent(unexpected, "cleanup");
			panic!("expected scope conflict error");
		}
		Err(e) => e,
	};
	assert!(overlap_err.to_string().contains("scope conflict"));

	// Read-only `research` worker reading the same directory does NOT conflict and needs no write lease.
	let reader_launch = prepare_subagent(
		SubagentSpec {
			prompt: "read-only scout".into(),
			role: Some("research".into()),
			reads: Some(vec!["src/loop_v1/tools/delegate".into()]),
			..SubagentSpec::default()
		},
		false,
	)
	.expect("research worker should not conflict with mutating worker");
	let reader_id = reader_launch.task_id;
	discard_unspawned_subagent(reader_launch, "test cleanup");
	discard_unspawned_subagent(active_launch, "test cleanup");
	drop_record(reader_id);
	drop_record(active_id);
}

#[tokio::test]
async fn nested_scope_containment_enforced_and_inherited_on_prepare() {
	let parent_scope = crate::loop_v1::swarm::worktree::TaskScope::try_new(
		["src/loop_v1/tools/delegate"],
		["src/loop_v1/tools/delegate", "src/loop_v1/swarm"],
	)
	.expect("parent scope");
	let parent_ctx = crate::loop_v1::tools::workspace::SwarmTaskContext::new_root(1, 4)
		.with_scope(parent_scope);

	crate::loop_v1::tools::workspace::with_task_workspace(parent_ctx, async {
		let _guard = COUNTER_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
		// 1. Valid child research scout narrowed inside parent readable scope.
		let ok_reader = prepare_subagent(
			SubagentSpec {
				prompt: "inspect types".into(),
				role: Some("research".into()),
				reads: Some(vec!["src/loop_v1/swarm/types.rs".into()]),
				..SubagentSpec::default()
			},
			false,
		)
		.expect("contained child reader should succeed");
		let ok_reader_id = ok_reader.task_id;
		discard_unspawned_subagent(ok_reader, "cleanup");
		drop_record(ok_reader_id);

		// 2. Child reader attempting to escape parent reads fails.
		let bad_reader = prepare_subagent(
			SubagentSpec {
				prompt: "escape read".into(),
				role: Some("research".into()),
				reads: Some(vec!["src/main.rs".into()]),
				..SubagentSpec::default()
			},
			false,
		);
		assert!(bad_reader.is_err(), "child read escaping parent must fail");

		// 3. Child mutating worker attempting to write to parent read-only path fails.
		let bad_writer = prepare_subagent(
			SubagentSpec {
				prompt: "escape write".into(),
				role: Some("engineer".into()),
				worktree: Some(false),
				owns: Some(vec!["src/loop_v1/swarm/types.rs".into()]),
				..SubagentSpec::default()
			},
			false,
		);
		assert!(
			bad_writer.is_err(),
			"child write outside parent owns must fail"
		);

		// 4. Child mutating worker passing explicit empty `owns: []` to widen restricted parent fails.
		let widen_writer = prepare_subagent(
			SubagentSpec {
				prompt: "widen write".into(),
				role: Some("engineer".into()),
				worktree: Some(false),
				owns: Some(vec![]),
				..SubagentSpec::default()
			},
			false,
		);
		assert!(
			widen_writer.is_err(),
			"explicit empty owns must not widen restricted parent"
		);

		// 5. Child mutating worker omitting `owns`/`reads` inherits parent bounds cleanly.
		let inherited = prepare_subagent(
			SubagentSpec {
				prompt: "inherit parent scope".into(),
				role: Some("engineer".into()),
				worktree: Some(false),
				owns: None,
				reads: None,
				..SubagentSpec::default()
			},
			false,
		)
		.expect("omitted scopes inherit parent bounds");
		let inherited_id = inherited.task_id;
		let rec = get_subagent_record(inherited_id).expect("record exists");
		assert_eq!(rec.owns, vec!["src/loop_v1/tools/delegate".to_string()]);
		assert!(rec.reads.contains(&"src/loop_v1/swarm".to_string()));
		discard_unspawned_subagent(inherited, "cleanup");
		drop_record(inherited_id);
	})
	.await;
}

#[test]
fn host_write_lease_held_for_worktree_false_and_released_on_discard_finish_and_drop() {
	let _guard = COUNTER_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
	let host_ws = &*crate::loop_v1::tools::workspace::WORKSPACE_ROOT;
	assert!(!crate::loop_v1::swarm::worktree::is_host_write_lease_held(
		host_ws
	));

	// Prepare explicit worktree=false mutating worker (does NOT require a clean host checkout!).
	let first = prepare_subagent(
		SubagentSpec {
			prompt: "exclusive host task 1".into(),
			role: Some("engineer".into()),
			worktree: Some(false),
			owns: Some(vec!["src/loop_v1/tools/workspace.rs".into()]),
			..SubagentSpec::default()
		},
		false,
	)
	.expect("acquire host write lease");
	let first_id = first.task_id;
	assert!(crate::loop_v1::swarm::worktree::is_host_write_lease_held(
		host_ws
	));
	let first_rec = get_subagent_record(first_id).expect("record");
	assert!(
		first_rec
			.base_revision
			.as_deref()
			.is_some_and(|s| !s.is_empty()),
		"host base_revision should be captured from HEAD"
	);

	// Disjoint owns STILL blocked on host checkout because exclusive host write lease is held!
	let conflict = match prepare_subagent(
		SubagentSpec {
			prompt: "exclusive host task 2".into(),
			role: Some("engineer".into()),
			worktree: Some(false),
			owns: Some(vec!["src/loop_v1/tools/refactor.rs".into()]),
			..SubagentSpec::default()
		},
		false,
	) {
		Ok(unexpected) => {
			discard_unspawned_subagent(unexpected, "cleanup");
			panic!("expected host write lease conflict");
		}
		Err(e) => e,
	};
	assert!(conflict.to_string().contains("host write lease conflict"));

	// Path A: discard_unspawned_subagent releases the lease immediately.
	discard_unspawned_subagent(first, "discarded");
	assert!(!crate::loop_v1::swarm::worktree::is_host_write_lease_held(
		host_ws
	));
	drop_record(first_id);

	// Path B: terminal finish_subagent releases the lease, and dropping unspawned guard also releases.
	let second = prepare_subagent(
		SubagentSpec {
			prompt: "exclusive host task 3".into(),
			role: Some("engineer".into()),
			worktree: Some(false),
			..SubagentSpec::default()
		},
		false,
	)
	.expect("reacquire after discard");
	let second_id = second.task_id;
	assert!(crate::loop_v1::swarm::worktree::is_host_write_lease_held(
		host_ws
	));
	finish_subagent(
		second_id,
		WorkerOutcome::Completed("done".into()),
		25,
		false,
	);
	assert!(!crate::loop_v1::swarm::worktree::is_host_write_lease_held(
		host_ws
	));
	drop(second);
	drop_record(second_id);

	// Path C: raw drop of PreparedSubagentLaunch without discard/finish still releases lease.
	let third = prepare_subagent(
		SubagentSpec {
			prompt: "dropped launch".into(),
			role: Some("engineer".into()),
			worktree: Some(false),
			..SubagentSpec::default()
		},
		false,
	)
	.expect("reacquire after finish");
	let third_id = third.task_id;
	assert!(crate::loop_v1::swarm::worktree::is_host_write_lease_held(
		host_ws
	));
	drop(third);
	assert!(!crate::loop_v1::swarm::worktree::is_host_write_lease_held(
		host_ws
	));
	QUEUED_SUBAGENTS.fetch_sub(1, Ordering::Relaxed);
	drop_record(third_id);
}

#[test]
fn telemetry_manifest_distinguishes_missing_cost_and_budget_stop() {
	let mut record = make_record(77_000, "completed");
	let meta = super::report::record_meta(&record).join(" · ");
	assert!(meta.contains("spend: unavailable"));
	assert!(meta.contains("prompt: ?"));
	let manifest = super::report::SubagentManifest::from_record(&record);
	let value = serde_json::to_value(manifest).expect("manifest JSON");
	assert_eq!(value["cost_reported"], false);
	assert_eq!(value["stop_reason"], "completed");
	assert!(value.get("prompt_tokens").is_none());
	record.cost_usd = 0.01;
	assert!(
		super::report::record_meta(&record)
			.join(" · ")
			.contains("spend: $0.01000")
	);
	assert!(super::report::SubagentManifest::from_record(&record).cost_reported);
	record.cost_usd = 0.0;

	record.budget_exhausted = Some("token budget reached".to_string());
	let manifest = super::report::SubagentManifest::from_record(&record);
	let value = serde_json::to_value(manifest).expect("manifest JSON");
	assert_eq!(value["stop_reason"], "budget_exhausted");
}

#[tokio::test]
async fn cached_tokens_retries_and_json_summary_manifest_rendering() {
	let guard = COUNTER_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
	let task_id = 77_001;
	let long_raw_output = format!(
		"Implemented telemetry foundation cleanly.\n{}",
		"Detailed line of raw worker output.\n".repeat(40)
	);
	if let Ok(mut records) = SUBAGENT_RECORDS.write() {
		let mut rec = make_record(task_id, "running");
		rec.owns = vec!["src/loop_v1/tools/delegate".into()];
		rec.reads = vec![
			"src/loop_v1/tools/delegate".into(),
			"src/loop_v1/swarm".into(),
		];
		records.push(rec);
	}

	super::state::record_turn_telemetry(
		task_id,
		1,
		20,
		&TurnUsageSummary {
			input_tokens: Some(1_000),
			output_tokens: Some(500),
			total_tokens: Some(1_500),
			cached_tokens: Some(900),
			turn_cost: Some(0.002),
			..TurnUsageSummary::default()
		},
		120,
	);
	super::state::record_subagent_retry(task_id);
	super::state::record_subagent_retry(task_id);
	super::state::record_turn_telemetry(
		task_id,
		2,
		20,
		&TurnUsageSummary {
			input_tokens: Some(1_200),
			output_tokens: Some(900),
			total_tokens: Some(2_100),
			cached_tokens: Some(1_600),
			turn_cost: Some(0.003),
			..TurnUsageSummary::default()
		},
		340,
	);
	super::state::update_subagent_revision_metadata(
		task_id,
		Some("111111111111".into()),
		Some("222222222222".into()),
		vec![
			"src/loop_v1/tools/delegate/spec.rs".into(),
			"src/unrelated.rs".into(),
		],
		vec!["src/unrelated.rs".into()],
		Some(" 2 files changed, 40 insertions(+)".into()),
	);
	ACTIVE_SUBAGENTS.fetch_add(1, Ordering::Relaxed);
	finish_subagent(
		task_id,
		WorkerOutcome::Completed(long_raw_output.clone()),
		450,
		false,
	);
	drop(guard);

	let rec = get_subagent_record(task_id).expect("record exists");
	assert_eq!(rec.tokens_used, 3_600);
	assert_eq!(rec.cached_tokens, 2_500);
	assert_eq!(rec.prompt_tokens, Some(2_200));
	assert_eq!(rec.completion_tokens, Some(1_400));
	assert!(rec.cost_reported);
	assert_eq!(rec.retries, 2);
	assert_eq!(rec.turns_used, 2);
	assert_eq!(rec.base_revision.as_deref(), Some("111111111111"));
	assert_eq!(rec.head_revision.as_deref(), Some("222222222222"));
	assert_eq!(rec.off_scope_files, vec!["src/unrelated.rs".to_string()]);

	// 1. Default human result action still returns full raw output verbatim.
	let raw = super::tool::delegate_task_exec(
		serde_json::from_value(serde_json::json!({
			"action": "result",
			"task_id": task_id
		}))
		.unwrap(),
	)
	.await
	.expect("default result");
	assert!(raw.starts_with(&format!("--- Result for Subagent #{task_id} (")));
	assert!(raw.contains(&long_raw_output));
	assert!(raw.contains("prompt: 2200"));
	assert!(raw.contains("completion: 1400"));
	assert!(raw.contains("spend: $0.00500"));

	// 2. summary_only human report is concise and omits the full raw body.
	let human_summary = super::tool::delegate_task_exec(
		serde_json::from_value(serde_json::json!({
			"action": "result",
			"task_id": task_id,
			"summary_only": true
		}))
		.unwrap(),
	)
	.await
	.expect("summary result");
	assert!(human_summary.contains("cached: 2500"));
	assert!(human_summary.contains("retries: 2"));
	assert!(human_summary.contains("off_scope_files: src/unrelated.rs"));
	assert!(human_summary.len() < long_raw_output.len());

	// 3. json_output result action renders structured concise JSON manifest.
	let json_manifest = super::tool::delegate_task_exec(
		serde_json::from_value(serde_json::json!({
			"action": "result",
			"task_id": task_id,
			"json_output": true
		}))
		.unwrap(),
	)
	.await
	.expect("json result");
	let v: serde_json::Value = serde_json::from_str(&json_manifest).expect("valid json");
	assert_eq!(v["id"], task_id);
	assert_eq!(v["tokens_used"], 3600);
	assert_eq!(v["prompt_tokens"], 2200);
	assert_eq!(v["completion_tokens"], 1400);
	assert_eq!(v["cost_reported"], true);
	assert_eq!(v["stop_reason"], "completed");
	assert_eq!(v["cached_tokens"], 2500);
	assert_eq!(v["retries"], 2);
	assert_eq!(v["base_revision"], "111111111111");
	assert_eq!(v["head_revision"], "222222222222");
	assert_eq!(
		v["changed_files"],
		serde_json::json!(["src/loop_v1/tools/delegate/spec.rs", "src/unrelated.rs"])
	);
	assert_eq!(
		v["off_scope_files"],
		serde_json::json!(["src/unrelated.rs"])
	);
	assert_eq!(v["raw_output_available"], true);
	assert_eq!(v["output_chars"], long_raw_output.chars().count());
	let summary_text = v["summary"].as_str().expect("summary");
	assert!(
		summary_text.chars().count() <= 240,
		"{} chars",
		summary_text.chars().count()
	);

	// 4. list action with json_output renders structured pool + tasks JSON.
	let list_json = super::tool::delegate_task_exec(
		serde_json::from_value(serde_json::json!({
			"action": "list",
			"status_filter": "completed",
			"json_output": true
		}))
		.unwrap(),
	)
	.await
	.expect("json list");
	let lv: serde_json::Value = serde_json::from_str(&list_json).expect("valid list json");
	assert!(lv["pool"]["total"].as_u64().unwrap() >= 1);
	assert!(
		lv["tasks"]
			.as_array()
			.unwrap()
			.iter()
			.any(|t| t["id"] == task_id && t["cached_tokens"] == 2500)
	);
	drop_record(task_id);
}

#[tokio::test]
async fn finished_record_keeps_raw_output_and_exposes_bounded_structured_capture() {
	let guard = COUNTER_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
	let task_id = 79_001;
	if let Ok(mut records) = SUBAGENT_RECORDS.write() {
		records.push(make_record(task_id, "running"));
	}
	ACTIVE_SUBAGENTS.fetch_add(1, Ordering::Relaxed);
	let raw = "Implemented the structured capture boundary.\n\n[[WORKER_RESULT]]\n```json\n{\"status\":\"blocked\",\"summary\":\"needs review\",\"findings\":[\"scope check pending\"],\"changed_files\":[\"src/loop_v1/swarm.rs\"],\"verification\":\"cargo check ok\",\"future_field\":true}\n```\n".to_string();
	finish_subagent(task_id, WorkerOutcome::Completed(raw.clone()), 19, false);
	drop(guard);

	let record = get_subagent_record(task_id).expect("finished record exists");
	assert_eq!(record.status, "completed");
	assert_eq!(record.result.as_deref(), Some(raw.as_str()));
	let structured = record.structured().expect("structured capture");
	assert_eq!(structured.status.as_str(), "blocked");
	assert_eq!(structured.summary, "needs review");
	assert_eq!(structured.findings, vec!["scope check pending".to_string()]);
	assert_eq!(
		structured.changed_files,
		vec!["src/loop_v1/swarm.rs".to_string()]
	);
	assert_eq!(structured.verification, "cargo check ok");
	assert_eq!(record.clone().structured(), Some(structured.clone()));
	let restored: SubagentRecord =
		serde_json::from_str(&serde_json::to_string(&record).unwrap()).unwrap();
	assert_eq!(restored.structured, Some(structured));

	let manifest = super::tool::delegate_task_exec(
		serde_json::from_value(json!({
			"action": "result",
			"task_id": task_id,
			"json_output": true
		}))
		.expect("valid args"),
	)
	.await
	.expect("json result");
	let value: serde_json::Value =
		serde_json::from_str(&manifest).expect("valid json manifest");
	assert_eq!(value["structured"]["status"], "blocked");
	assert_eq!(value["structured"]["summary"], "needs review");
	assert_eq!(value["structured"]["verification"], "cargo check ok");
	assert_eq!(value["summary"], "needs review");
	assert_eq!(value["output_chars"], raw.chars().count());
	assert_eq!(value["raw_output_available"], true);

	let summary_only = super::tool::delegate_task_exec(
		serde_json::from_value(json!({
			"action": "result",
			"task_id": task_id,
			"summary_only": true
		}))
		.expect("valid args"),
	)
	.await
	.expect("summary result");
	assert!(summary_only.contains("result: blocked"));
	assert!(summary_only.contains("needs review"));
	assert!(summary_only.contains("raw output"));
	drop_record(task_id);
}

fn envelope(
	max_depth: usize,
	may_delegate: bool,
	max_turns: Option<usize>,
) -> AutonomyEnvelope {
	AutonomyEnvelope {
		max_depth,
		may_delegate,
		max_turns,
	}
}

#[tokio::test]
#[allow(
	clippy::await_holding_lock,
	reason = "serializes test access to shared globals across in-memory futures"
)]
async fn parent_autonomy_blocks_and_cannot_be_amplified_through_generic_delegate() {
	let _guard = COUNTER_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());

	let forbidden =
		SwarmTaskContext::new_root(1, 4).with_autonomy(envelope(3, false, Some(6)));
	let err = with_task_workspace(forbidden, async {
		prepare_subagent_launch(
			SubagentSpec {
				prompt: "forbidden delegate".into(),
				role: Some("polecat".into()),
				worktree: Some(false),
				..SubagentSpec::default()
			},
			false,
		)
	})
	.await
	.err()
	.expect("parent with may_delegate=false must reject any launch");
	assert!(
		err.to_string()
			.contains("parent autonomy forbids delegation"),
		"{err}"
	);

	let parent = SwarmTaskContext::new_root(1, 2).with_autonomy(envelope(2, true, Some(6)));
	let err = with_task_workspace(parent, async {
		prepare_subagent_launch(
			SubagentSpec {
				prompt: "amplified depth".into(),
				role: Some("research".into()),
				autonomy: Some(envelope(4, true, Some(6))),
				..SubagentSpec::default()
			},
			false,
		)
	})
	.await
	.err()
	.expect("child cannot widen persisted depth");
	assert!(
		err.to_string().contains("exceeds parent max_depth"),
		"{err}"
	);

	let parent = SwarmTaskContext::new_root(1, 4).with_autonomy(envelope(4, true, Some(6)));
	let err = with_task_workspace(parent, async {
		prepare_subagent_launch(
			SubagentSpec {
				prompt: "amplified turns".into(),
				role: Some("research".into()),
				max_turns: Some(7),
				..SubagentSpec::default()
			},
			false,
		)
	})
	.await
	.err()
	.expect("explicit turns above the parent cap must fail");
	assert!(err.to_string().contains("exceeds autonomy cap 6"), "{err}");
}

#[tokio::test]
#[allow(
	clippy::await_holding_lock,
	reason = "serializes test access to shared globals across in-memory futures"
)]
async fn launch_envelope_freezes_turn_cap_and_depth_across_nested_launches() {
	let _guard = COUNTER_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());

	// The parent envelope is narrower than the live config: descendants keep the frozen policy.
	let parent = SwarmTaskContext::new_root(1, 3).with_autonomy(envelope(3, true, Some(7)));
	let child = with_task_workspace(parent, async {
		prepare_subagent_launch(
			SubagentSpec {
				prompt: "nested lead".into(),
				role: Some("convoy_lead".into()),
				..SubagentSpec::default()
			},
			false,
		)
	})
	.await
	.expect("child launch");
	assert_eq!(child.limits.max_turns, 7);
	assert_eq!(child.max_depth, 3);
	assert_eq!(child.autonomy, envelope(3, true, Some(7)));
	let child_ctx =
		SwarmTaskContext::new_root(child.depth, child.max_depth).with_autonomy(child.autonomy);
	let child_id = child.task_id;
	drop(child);

	let grandchild = with_task_workspace(child_ctx.clone(), async {
		prepare_subagent_launch(
			SubagentSpec {
				prompt: "nested scout".into(),
				role: Some("research".into()),
				..SubagentSpec::default()
			},
			false,
		)
	})
	.await
	.expect("grandchild inherits the frozen envelope");
	assert_eq!(grandchild.limits.max_turns, 7);
	assert_eq!(grandchild.autonomy.max_turns, Some(7));
	assert_eq!(grandchild.max_depth, 3);
	let grandchild_id = grandchild.task_id;
	drop(grandchild);

	let err = with_task_workspace(child_ctx.clone(), async {
		prepare_subagent_launch(
			SubagentSpec {
				prompt: "widen turns".into(),
				role: Some("research".into()),
				max_turns: Some(8),
				..SubagentSpec::default()
			},
			false,
		)
	})
	.await
	.err()
	.expect("turn cap cannot be widened");
	assert!(err.to_string().contains("exceeds autonomy cap 7"), "{err}");

	let err = with_task_workspace(child_ctx, async {
		prepare_subagent_launch(
			SubagentSpec {
				prompt: "widen depth".into(),
				role: Some("research".into()),
				autonomy: Some(envelope(8, true, Some(7))),
				..SubagentSpec::default()
			},
			false,
		)
	})
	.await
	.err()
	.expect("config-level depth cannot widen a frozen envelope");
	assert!(
		err.to_string().contains("exceeds parent max_depth"),
		"{err}"
	);

	QUEUED_SUBAGENTS.fetch_sub(2, Ordering::SeqCst);
	finish_subagent(grandchild_id, WorkerOutcome::Cancelled, 0, false);
	finish_subagent(child_id, WorkerOutcome::Cancelled, 0, false);
	drop_record(grandchild_id);
	drop_record(child_id);
}

#[tokio::test]
#[allow(
	clippy::await_holding_lock,
	reason = "serializes test access to shared globals across in-memory futures"
)]
async fn leaf_and_depth_ceiling_roles_cannot_gain_delegation() {
	let _guard = COUNTER_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());

	let leaf = prepare_subagent_launch(
		SubagentSpec {
			prompt: "leaf scout".into(),
			role: Some("research".into()),
			autonomy: Some(envelope(4, true, Some(3))),
			..SubagentSpec::default()
		},
		false,
	)
	.expect("narrowing request is valid");
	assert!(!leaf.autonomy.may_delegate, "leaf role gained delegation");
	assert!(
		leaf.scope.read_only,
		"leaf role must enforce read-only scope"
	);
	assert_eq!(leaf.autonomy.max_turns, Some(3));
	assert_eq!(leaf.limits.max_turns, 3);
	let leaf_id = leaf.task_id;
	drop(leaf);

	let ceiling = SwarmTaskContext::new_root(4, 4).with_autonomy(envelope(4, true, None));
	let err = with_task_workspace(ceiling, async {
		prepare_subagent_launch(
			SubagentSpec {
				prompt: "lead beyond ceiling".into(),
				role: Some("convoy_lead".into()),
				..SubagentSpec::default()
			},
			false,
		)
	})
	.await
	.err()
	.expect("a lead at the depth ceiling cannot delegate further");
	assert!(err.to_string().contains("depth"), "{err}");

	QUEUED_SUBAGENTS.fetch_sub(1, Ordering::SeqCst);
	finish_subagent(leaf_id, WorkerOutcome::Cancelled, 0, false);
	drop_record(leaf_id);
}

#[tokio::test]
#[allow(
	clippy::await_holding_lock,
	reason = "serializes test access to shared globals across in-memory futures"
)]
async fn convoy_touch_paths_become_child_write_scope() {
	let _guard = COUNTER_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
	let parent_scope = crate::loop_v1::swarm::worktree::TaskScope::try_new(
		["src/loop_v1/swarm"],
		["src/loop_v1/swarm"],
	)
	.expect("parent scope");

	let child = with_task_workspace(
		SwarmTaskContext::new_root(1, 4).with_scope(parent_scope.clone()),
		async {
			prepare_subagent_launch(
				SubagentSpec {
					prompt: "convoy scoped writer".into(),
					role: Some("engineer".into()),
					worktree: Some(true),
					owns: Some(vec!["src/loop_v1/swarm/contract.rs".into()]),
					..SubagentSpec::default()
				},
				false,
			)
		},
	)
	.await
	.expect("touch path contained in parent scope");
	assert_eq!(
		child.scope.owns,
		vec!["src/loop_v1/swarm/contract.rs".to_string()]
	);
	let child_id = child.task_id;
	// An isolated worker gets a worktree under the crate, and a discard keeps it on purpose, so
	// this test takes its own down afterwards.
	let child_worktree = child.task_worktree.clone();

	let err = with_task_workspace(
		SwarmTaskContext::new_root(1, 4).with_scope(parent_scope),
		async {
			prepare_subagent_launch(
				SubagentSpec {
					prompt: "convoy escape".into(),
					role: Some("engineer".into()),
					worktree: Some(true),
					owns: Some(vec!["src/main.rs".into()]),
					..SubagentSpec::default()
				},
				false,
			)
		},
	)
	.await
	.err()
	.expect("touch path outside parent scope must be refused");
	assert!(err.to_string().contains("scope"), "{err}");

	discard_unspawned_subagent(
		crate::loop_v1::tools::delegate::PreparedSubagentLaunch {
			task_id: child_id,
			spec: SubagentSpec::default(),
			prepared: child,
		},
		"test cleanup",
	);
	drop_record(child_id);
	if let Some(worktree) = child_worktree {
		crate::loop_v1::swarm::worktree::remove_task_worktree(
			&WORKSPACE_ROOT,
			&worktree.worktree_git_root,
			Some(&worktree.branch),
			true,
		)
		.expect("take the test's worktree down");
	}
}
#[tokio::test]
async fn unicode_revisions_and_json_summary_are_char_safe_and_bounded() {
	let guard = COUNTER_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
	let task_id = 79_002;
	if let Ok(mut records) = SUBAGENT_RECORDS.write() {
		records.push(make_record(task_id, "running"));
	}
	ACTIVE_SUBAGENTS.fetch_add(1, Ordering::Relaxed);
	let base = format!("{}deadbeef", "🦀".repeat(9));
	let head = format!("{}cafebabe", "λ".repeat(20));
	super::state::update_subagent_revision_metadata(
		task_id,
		Some(base.clone()),
		Some(head.clone()),
		vec![],
		vec![],
		None,
	);
	let raw = format!("First line.\n{}\ntrailing", "🦀".repeat(300));
	finish_subagent(task_id, WorkerOutcome::Completed(raw), 1, false);
	drop(guard);

	let summary_only = super::tool::delegate_task_exec(
		serde_json::from_value(serde_json::json!({
			"action": "result",
			"task_id": task_id,
			"summary_only": true
		}))
		.expect("valid args"),
	)
	.await
	.expect("summary result");
	let expected_base: String = base.chars().take(12).collect();
	let expected_head: String = head.chars().take(12).collect();
	assert!(
		summary_only.contains(&format!("revisions: {expected_base} -> {expected_head}")),
		"{summary_only}"
	);
	assert!(!summary_only.contains('\u{fffd}'));

	let record = get_subagent_record(task_id).expect("record exists");
	let manifest = super::report::SubagentManifest::from_record(&record);
	let summary = manifest.summary.expect("bounded json summary");
	assert!(summary.chars().count() <= 240);
	assert!(summary.ends_with('…'), "{summary}");
	drop_record(task_id);
}

#[tokio::test]
#[allow(
	clippy::await_holding_lock,
	reason = "serializes test access to shared globals across in-memory futures"
)]
async fn prepared_subagent_retains_complete_originating_session() {
	let _guard = COUNTER_TEST_LOCK.lock().unwrap();
	let budget = Arc::new(SharedBudget::default());
	let scope = SessionScope::interactive(77, Arc::clone(&budget));
	let prepared = with_session_scope(scope, async {
		prepare_subagent_launch(
			SubagentSpec {
				prompt: "read only".to_string(),
				role: Some("research".to_string()),
				..Default::default()
			},
			false,
		)
	})
	.await
	.expect("prepared launch should retain its session");
	assert_eq!(prepared.session_scope.interactive_id, Some(77));
	assert!(Arc::ptr_eq(&prepared.session_scope.budget, &budget));
	let session_workspace = prepared.session_scope.workspace.as_ref().unwrap();
	assert_eq!(session_workspace.root, WORKSPACE_ROOT.as_path());
	assert!(prepared.task_worktree.is_none());
	assert!(prepared.scope.read_only);
	QUEUED_SUBAGENTS.fetch_sub(1, Ordering::Relaxed);
	finish_subagent(
		prepared.task_id,
		WorkerOutcome::Completed("test cleanup".into()),
		0,
		false,
	);
}

#[cfg(test)]
mod lazy_mcp_request_tests {
	use super::*;

	#[test]
	fn undiscovered_requested_mcp_fails_closed_with_discovery_hint() {
		let spec = SubagentSpec {
			prompt: "Use the requested MCP tool".to_string(),
			tool_policy: Some(TaskToolPolicy {
				mcp_tools: Some(vec!["ddgs/search_text".to_string()]),
				..TaskToolPolicy::default()
			}),
			..SubagentSpec::default()
		};
		let Err(error) = prepare_subagent_launch(spec, false) else {
			panic!("undiscovered MCP request unexpectedly prepared a child");
		};
		assert!(error.to_string().contains("/mcp discover"));
	}
}

#[cfg(test)]
mod skills_tests {
	use super::*;

	#[tokio::test]
	#[allow(
		clippy::await_holding_lock,
		reason = "serializes test access to shared globals across in-memory futures"
	)]
	async fn a_task_names_skills_and_an_unknown_one_fails_before_anything_is_taken() {
		let _guard = COUNTER_TEST_LOCK.lock().unwrap();
		let unknown = prepare_subagent_launch(
			SubagentSpec {
				prompt: "read only".to_string(),
				skills: vec!["no-such-skill".to_string()],
				..Default::default()
			},
			false,
		);
		let error = match unknown {
			Err(error) => error.to_string(),
			Ok(_) => panic!("an unknown skill cannot launch a worker"),
		};
		assert!(
			error.starts_with(
				"unknown skill `no-such-skill`; installed: cfo-strategy, cyber-review, ",
			),
			"{error}"
		);

		let budget = Arc::new(SharedBudget::default());
		let scope = SessionScope::interactive(78, Arc::clone(&budget));
		let prepared = with_session_scope(scope, async {
			prepare_subagent_launch(
				SubagentSpec {
					prompt: "read only".to_string(),
					role: Some("analyst".to_string()),
					// Trimmed, deduplicated, and blanks dropped.
					skills: vec![
						" data-analysis ".to_string(),
						"data-analysis".to_string(),
						String::new(),
					],
					..Default::default()
				},
				false,
			)
		})
		.await
		.expect("a task with an installed skill prepares");
		assert_eq!(prepared.skills, ["data-analysis"]);
		QUEUED_SUBAGENTS.fetch_sub(1, Ordering::Relaxed);
		finish_subagent(
			prepared.task_id,
			WorkerOutcome::Completed("test cleanup".into()),
			0,
			false,
		);
	}

	#[test]
	fn a_role_without_the_tools_the_method_names_is_refused() {
		let _guard = COUNTER_TEST_LOCK.lock().unwrap();
		let refused = prepare_subagent_launch(
			SubagentSpec {
				prompt: "read only".to_string(),
				role: Some("research".to_string()),
				skills: vec!["data-analysis".to_string()],
				..Default::default()
			},
			false,
		);
		let Err(error) = refused else {
			panic!("a research worker cannot run the data method");
		};
		assert_eq!(
			error.to_string(),
			"skill `data-analysis` names tools the `research` role is not given: csv_profile. \
			 Its method belongs to the `analyst` role."
		);
	}
}
