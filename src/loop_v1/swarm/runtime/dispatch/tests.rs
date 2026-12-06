use std::sync::atomic::Ordering;

use crate::loop_v1::swarm::delegate::COUNTER_TEST_LOCK;

use super::{dispatch_ready_wave, dispatch_ready_wave_automatic, dispatch_spec, probe};
use crate::loop_v1::swarm::runtime::control::{
	ConvoySupervisorState, convoy_supervisor_status, pause_convoy, resume_convoy,
};
use crate::loop_v1::{
	dotenv::Env,
	swarm::delegate::{
		SubagentNotification, failed_subagent_count, get_subagent_record,
		reset_test_launch_probe, subscribe_subagent_events, test_drive_starts,
		test_spawn_calls,
	},
	swarm::{
		contract::AutonomyEnvelope,
		convoy::{
			ConvoyTask, ConvoyTaskSpec, ConvoyTaskStatus, claim_ready_wave, create_convoy,
			get_convoy, list_escalations,
		},
		swarm_config_snapshot,
	},
};

fn test_env() -> Env {
	Env::from_toml_str("personal = \"sk-test\"\nor_url = \"https://example.test/v1\"")
		.expect("minimal env")
}

fn task_of(convoy_id: &str) -> ConvoyTask {
	get_convoy(convoy_id)
		.expect("convoy still present")
		.tasks
		.remove(0)
}

fn escalation_count_for(convoy_id: &str) -> usize {
	list_escalations(false)
		.iter()
		.filter(|record| record.convoy_id.as_deref() == Some(convoy_id))
		.count()
}

#[test]
fn pause_before_claim_linearizes_without_later_claim_or_provider_activity() {
	let _guard = COUNTER_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
	let convoy = create_convoy(
		"Paused automatic dispatch",
		"A paused supervisor must not claim or contact a provider",
		vec![ConvoyTaskSpec {
			id: "paused-task".into(),
			title: "Paused task".into(),
			prompt: "must remain pending".into(),
			role: Some("research".into()),
			depends_on: vec![],
			touch_paths: vec![],
			acceptance_filter: None,
			model: Some("glm".into()),
			max_turns: Some(1),
			contract: None,
			autonomy: None,
			tool_policy: None,
		}],
	)
	.expect("valid convoy");
	reset_test_launch_probe();
	probe::reset();
	probe::PARK_BEFORE_AUTOMATIC_CLAIM.store(true, Ordering::SeqCst);
	let convoy_id = convoy.id.clone();
	let dispatcher =
		std::thread::spawn(move || dispatch_ready_wave_automatic(&test_env(), &convoy_id));

	// The dispatcher is parked before its final running check and the synchronous claim. Pause
	// must return before it is released; a stale pre-pause decision must not leak through.
	probe::AUTOMATIC_CLAIM_PARKED.wait();
	pause_convoy(&convoy.id);
	probe::AUTOMATIC_CLAIM_RELEASE.wait();
	let output = dispatcher
		.join()
		.expect("automatic dispatcher did not panic")
		.expect("pause is ok");
	assert!(output.is_none(), "paused dispatch must be skipped");
	let task = task_of(&convoy.id);
	assert_eq!(task.status, ConvoyTaskStatus::Pending);
	assert_eq!(
		task.attempt, 0,
		"paused dispatch must not claim a generation"
	);
	assert_eq!(probe::PREPARED_ID.load(Ordering::SeqCst), 0);
	assert_eq!(test_spawn_calls(), 0);
	assert_eq!(test_drive_starts(), 0);
	assert_eq!(
		convoy_supervisor_status(&convoy.id),
		ConvoySupervisorState::Paused
	);
	resume_convoy(&convoy.id);
}

#[test]
fn manual_dispatch_resumes_and_preserves_empty_wave_behavior() {
	let _guard = COUNTER_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
	let convoy = create_convoy(
		"Manual dispatch resumes",
		"Manual empty-wave dispatch remains available while resuming automation",
		vec![ConvoyTaskSpec {
			id: "already-running".into(),
			title: "Already running".into(),
			prompt: "already claimed without a provider".into(),
			role: Some("research".into()),
			depends_on: vec![],
			touch_paths: vec![],
			acceptance_filter: None,
			model: Some("glm".into()),
			max_turns: Some(1),
			contract: None,
			autonomy: None,
			tool_policy: None,
		}],
	)
	.expect("valid convoy");
	assert_eq!(claim_ready_wave(&convoy.id).expect("claim").len(), 1);
	pause_convoy(&convoy.id);
	reset_test_launch_probe();
	probe::reset();

	let output = dispatch_ready_wave(&test_env(), &convoy.id).expect("manual dispatch");
	assert!(output.contains("No dependency-ready tasks"), "{output}");
	assert_eq!(
		convoy_supervisor_status(&convoy.id),
		ConvoySupervisorState::Running
	);
	assert_eq!(probe::PREPARED_ID.load(Ordering::SeqCst), 0);
	assert_eq!(test_spawn_calls(), 0);
	assert_eq!(test_drive_starts(), 0);
}

#[test]
fn binding_precedes_drive_and_stale_claim_never_launches() {
	let _guard = COUNTER_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
	let convoy = create_convoy(
		"Dispatch race",
		"Verify worker-ID binding precedes spawn",
		vec![ConvoyTaskSpec {
			id: "race-task".into(),
			title: "Race task".into(),
			prompt: "inspect symbols".into(),
			role: Some("research".into()),
			depends_on: vec![],
			touch_paths: vec![],
			acceptance_filter: None,
			model: Some("glm".into()),
			max_turns: Some(1),
			contract: None,
			autonomy: None,
			tool_policy: None,
		}],
	)
	.expect("valid convoy");

	let mut events = subscribe_subagent_events();
	reset_test_launch_probe();
	probe::reset();
	probe::STALE_AFTER_PREPARE.store(true, Ordering::SeqCst);
	let failed_before = failed_subagent_count();

	// No worker needs to run: preparation allocates the ID, then the stale attempt is
	// detected before the spawn point, so dispatch can be driven synchronously.
	let output = dispatch_ready_wave(&test_env(), &convoy.id).expect("dispatch");
	let task = get_convoy(&convoy.id)
		.expect("convoy present")
		.tasks
		.remove(0);

	assert!(output.contains("Launch failures"), "{output}");
	assert_eq!(task.attempt, 2, "stale claim must be superseded");
	assert!(
		task.subagent_id.is_none(),
		"stale claim must not bind a worker"
	);
	assert_eq!(
		probe::SPAWN_CALLS_AT_BIND.load(Ordering::SeqCst),
		0,
		"worker was spawned before binding was attempted"
	);
	assert_eq!(
		probe::DRIVE_STARTS_AT_BIND.load(Ordering::SeqCst),
		0,
		"worker was driven before binding was attempted"
	);
	assert_eq!(test_spawn_calls(), 0, "stale claim launched a worker");
	assert_eq!(test_drive_starts(), 0, "stale claim drove a worker");
	assert!(
		failed_subagent_count() > failed_before,
		"discarded launch must publish a terminal failure"
	);

	let worker = probe::PREPARED_ID.load(Ordering::SeqCst);
	assert_ne!(worker, 0, "a worker ID must have been allocated");
	assert!(
		get_subagent_record(worker).is_none(),
		"unspawned record must be discarded"
	);
	let mut queued_event = false;
	let mut failure = None;
	while let Ok(event) = events.try_recv() {
		match event {
			SubagentNotification::Queued { id, .. } if id == worker => queued_event = true,
			SubagentNotification::Failed { id, error, .. } if id == worker => {
				failure = Some(error)
			}
			_ => {}
		}
	}
	assert!(
		queued_event,
		"prepared worker must announce its queued state"
	);
	let error = failure.expect("terminal failure notification for discarded worker");
	assert!(error.contains("stale attempt"), "{error}");
	assert!(error.contains("discarded before spawn"), "{error}");
	assert!(
		error.contains("no dedicated worker worktree was created"),
		"research workers must not create worktrees: {error}"
	);
}

#[test]
fn same_attempt_already_bound_discards_without_escalation_or_task_mutation() {
	let _guard = COUNTER_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
	let convoy = create_convoy(
		"Dispatch already-bound race",
		"Losing worker must not disturb the winning worker",
		vec![ConvoyTaskSpec {
			id: "race-task".into(),
			title: "Race task".into(),
			prompt: "inspect symbols".into(),
			role: Some("research".into()),
			depends_on: vec![],
			touch_paths: vec![],
			acceptance_filter: None,
			model: Some("glm".into()),
			max_turns: Some(1),
			contract: None,
			autonomy: None,
			tool_policy: None,
		}],
	)
	.expect("valid convoy");

	let mut events = subscribe_subagent_events();
	reset_test_launch_probe();
	probe::reset();
	probe::BOUND_AFTER_PREPARE.store(true, Ordering::SeqCst);
	let escalations_before = escalation_count_for(&convoy.id);
	let failed_before = failed_subagent_count();

	let output = dispatch_ready_wave(&test_env(), &convoy.id).expect("dispatch");
	let task = task_of(&convoy.id);
	assert!(output.contains("Launch failures"), "{output}");
	assert_eq!(task.attempt, 1, "generation must be untouched");
	assert_eq!(task.status, ConvoyTaskStatus::Running);
	assert_eq!(
		task.subagent_id,
		Some(99_991),
		"winning worker was replaced"
	);
	assert_eq!(task.branch.as_deref(), Some("loop/task-existing"));
	assert_eq!(
		task.artifact_summary.as_deref(),
		Some("original worker summary")
	);

	assert_eq!(
		probe::SPAWN_CALLS_AT_BIND.load(Ordering::SeqCst),
		0,
		"worker was spawned before binding was attempted"
	);
	assert_eq!(
		probe::DRIVE_STARTS_AT_BIND.load(Ordering::SeqCst),
		0,
		"worker was driven before binding was attempted"
	);
	assert_eq!(test_spawn_calls(), 0, "race launched a new worker");
	assert_eq!(test_drive_starts(), 0, "race drove a new worker");
	assert_eq!(
		escalation_count_for(&convoy.id),
		escalations_before,
		"an already-bound worker is healthy; no escalation is warranted"
	);
	assert!(
		failed_subagent_count() > failed_before,
		"discarded launch must publish a terminal failure"
	);

	let worker = probe::PREPARED_ID.load(Ordering::SeqCst);
	assert_ne!(worker, 0, "a worker ID must have been allocated");
	assert_ne!(worker, 99_991);
	assert!(
		get_subagent_record(worker).is_none(),
		"unspawned record must be discarded"
	);
	let mut queued_event = false;
	let mut failure = None;
	while let Ok(event) = events.try_recv() {
		match event {
			SubagentNotification::Queued { id, .. } if id == worker => queued_event = true,
			SubagentNotification::Failed { id, error, .. } if id == worker => {
				failure = Some(error)
			}
			_ => {}
		}
	}
	assert!(
		queued_event,
		"prepared worker must announce its queued state"
	);
	let error = failure.expect("terminal failure notification for discarded worker");
	assert!(error.contains("already has a worker"), "{error}");
	assert!(error.contains("discarded before spawn"), "{error}");
}

#[test]
fn dispatch_spec_carries_frozen_autonomy_and_convoy_scope() {
	let cfg = swarm_config_snapshot();
	let envelope = AutonomyEnvelope {
		max_depth: 2,
		may_delegate: true,
		max_turns: Some(4),
	};
	let convoy = create_convoy(
		"Propagation",
		"Convoy policy and scope must reach the child spec",
		vec![
			ConvoyTaskSpec {
				id: "writer".into(),
				title: "Writer".into(),
				prompt: "mutate scoped path".into(),
				role: Some("polecat".into()),
				depends_on: vec![],
				touch_paths: vec!["src/loop_v1/swarm".into()],
				acceptance_filter: None,
				model: None,
				max_turns: Some(3),
				contract: None,
				autonomy: Some(envelope),
				tool_policy: None,
			},
			ConvoyTaskSpec {
				id: "scout".into(),
				title: "Scout".into(),
				prompt: "read code".into(),
				role: Some("research".into()),
				depends_on: vec![],
				touch_paths: vec![],
				acceptance_filter: None,
				model: None,
				max_turns: None,
				contract: None,
				autonomy: Some(envelope),
				tool_policy: None,
			},
		],
	)
	.expect("valid convoy");

	for (id, expected_owns, expected_turns) in [
		("writer", Some(vec!["src/loop_v1/swarm".to_string()]), 3),
		("scout", None, 4),
	] {
		let task = convoy.tasks.iter().find(|task| task.id == id).expect(id);
		let spec = dispatch_spec(&convoy, task, &cfg);
		assert_eq!(spec.autonomy, Some(envelope), "{id}");
		assert_eq!(spec.owns, expected_owns, "{id}");
		assert_eq!(spec.max_turns, Some(expected_turns), "{id}");
		assert_eq!(
			spec.convoy_assignment.as_ref().map(|a| a.task_id.as_str()),
			Some(id)
		);
	}
}
