use serde_json::{Value, json};

use super::super::{args, handle_action, handle_with_health, sample_health};
use super::*;
use crate::{
	convoy::{
		ConvoyTaskSpec, ConvoyTaskStatus, create_convoy, state::set_test_store_mode,
		try_update_convoy_task,
	},
	runtime::{convoy_supervisor_status, pause_convoy},
};
use refinery_base::dotenv::Env;

fn scheduler_task(id: &str) -> ConvoyTaskSpec {
	ConvoyTaskSpec {
		id: id.to_string(),
		title: id.to_string(),
		prompt: "scheduler control fixture".to_string(),
		touch_paths: vec![format!("src/{id}.rs")],
		..Default::default()
	}
}

fn scheduler_fixture(title: &str) -> Convoy {
	set_test_store_mode(false);
	create_convoy(
		title,
		"exercise process-local scheduler controls",
		vec![scheduler_task("pending"), scheduler_task("completed")],
	)
	.expect("scheduler fixture")
}

#[tokio::test]
async fn scheduler_status_defaults_and_pause_reports_scope_and_counts() {
	let convoy = scheduler_fixture("dispatch-scheduler-status-and-pause");
	try_update_convoy_task(&convoy.id, "completed", |task| {
		task.status = ConvoyTaskStatus::Completed;
	})
	.expect("memory fixture update")
	.expect("completed fixture task");

	let paused = handle_action(args(json!({
		"action": "scheduler",
		"scheduler_action": "pause",
		"convoy_id": convoy.id,
		"json_output": true
	})))
	.await
	.expect("pause scheduler");
	let paused: Value = serde_json::from_str(&paused).expect("scheduler JSON object");
	assert!(paused.is_object());
	assert_eq!(paused["action"], "scheduler");
	assert_eq!(paused["scheduler_action"], "pause");
	assert_eq!(paused["scope"], "durable");
	assert_eq!(paused["convoy_id"], convoy.id);
	assert_eq!(paused["convoys"][0]["state"], "paused");
	assert_eq!(paused["convoys"][0]["task_counts"]["total"], 2);
	assert_eq!(paused["convoys"][0]["task_counts"]["pending"], 1);
	assert_eq!(paused["convoys"][0]["task_counts"]["completed"], 1);

	// Omitted scheduler_action defaults to status, and an omitted ID lists every Convoy.
	let all = handle_action(args(json!({"action": "scheduler", "json_output": true})))
		.await
		.expect("all scheduler status");
	let all: Value = serde_json::from_str(&all).expect("all status JSON");
	assert_eq!(all["scheduler_action"], "status");
	let entry = all["convoys"]
		.as_array()
		.expect("convoy status array")
		.iter()
		.find(|entry| entry["convoy_id"] == convoy.id)
		.expect("fixture in all-Convoy status");
	assert_eq!(entry["state"], "paused");
	assert_eq!(entry["task_counts"]["total"], 2);

	let human = handle_action(args(json!({
		"action": " SCHEDULER ",
		"scheduler_action": " STATUS ",
		"convoy_id": convoy.id
	})))
	.await
	.expect("human scheduler status");
	assert!(human.contains("Durable"), "{human}");
	assert!(human.contains("paused"), "{human}");
	assert!(human.contains("2 total"), "{human}");
	assert!(human.contains("1 completed"), "{human}");
}

#[tokio::test]
async fn scheduler_validation_precedes_control_side_effects() {
	let convoy = scheduler_fixture("dispatch-scheduler-validation");
	let error = handle_action(args(json!({
		"action": "scheduler",
		"scheduler_action": "bogus",
		"convoy_id": convoy.id,
		"json_output": true
	})))
	.await
	.unwrap_err();
	assert!(
		error.to_string().contains("unknown scheduler_action"),
		"{error}"
	);
	assert_eq!(
		convoy_supervisor_status(&convoy.id).as_str(),
		"running",
		"invalid operation changed supervisor state"
	);

	for operation in ["pause", "resume", "start"] {
		let error = handle_action(args(json!({
			"action": "scheduler", "scheduler_action": operation, "json_output": true
		})))
		.await
		.unwrap_err();
		assert!(
			error.to_string().contains("convoy_id"),
			"{operation}: {error}"
		);
	}
	let error = handle_action(args(json!({
		"action": "scheduler", "scheduler_action": "pause", "convoy_id": "missing"
	})))
	.await
	.unwrap_err();
	assert!(error.to_string().contains("unknown convoy"), "{error}");
	let error = handle_action(args(json!({
		"action": "scheduler", "convoy_id": "   "
	})))
	.await
	.unwrap_err();
	assert!(error.to_string().contains("convoy_id"), "{error}");
}

#[tokio::test]
async fn scheduler_resume_and_start_resume_without_blocking_on_completed_work() {
	let convoy = scheduler_fixture("dispatch-scheduler-resume-and-start");
	for task_id in ["pending", "completed"] {
		try_update_convoy_task(&convoy.id, task_id, |task| {
			task.status = ConvoyTaskStatus::Completed;
		})
		.expect("memory fixture update")
		.expect("completed fixture task");
	}

	for operation in ["resume", "start"] {
		pause_convoy(&convoy.id).expect("pause");
		let output = handle_scheduler_with_env(
			&args(json!({
				"action": "scheduler",
				"scheduler_action": operation,
				"convoy_id": convoy.id,
				"json_output": true
			})),
			|| {
				Ok(Env::from_toml_str(
					"personal = \"sk-test\"\nor_url = \"https://example.test/v1\"",
				)
				.expect("scheduler test env"))
			},
		)
		.await
		.unwrap_or_else(|error| panic!("{operation} failed: {error}"));
		let output: Value = serde_json::from_str(&output).expect("control JSON");
		assert_eq!(output["scheduler_action"], operation);
		assert_eq!(output["scope"], "durable");
		assert_eq!(output["convoys"][0]["state"], "running");
		assert_eq!(output["convoys"][0]["task_counts"]["completed"], 2);
		assert!(output["report"].as_str().unwrap().contains("running"));
	}
}

#[tokio::test]
async fn scheduler_health_gate_only_rejects_mutating_and_json_requests() {
	let convoy = scheduler_fixture("dispatch-scheduler-health-gate");
	let output = handle_with_health(
		args(json!({"action": "scheduler", "convoy_id": convoy.id})),
		|| sample_health(false, 0, None),
	)
	.await
	.expect("human-readable scheduler status is read-only in memory-only mode");
	assert!(output.contains(&convoy.id));

	for payload in [
		json!({
			"action": "scheduler", "scheduler_action": "pause", "convoy_id": convoy.id
		}),
		json!({"action": "scheduler", "convoy_id": convoy.id, "json_output": true}),
	] {
		let error = handle_with_health(args(payload), || sample_health(false, 0, None))
			.await
			.expect_err("controls and JSON status require durable persistence");
		assert!(error.to_string().contains("MEMORY-ONLY"), "{error}");
	}
	assert_eq!(convoy_supervisor_status(&convoy.id).as_str(), "running");
}
