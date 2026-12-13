use super::*;
use refinery_tools::workspace::with_task_workspace;
use rig::tool::Tool;
use serde_json::Value;
use std::sync::{Arc, Mutex};

fn synthetic_record(call: &EscalationCall, id: usize) -> EscalationRecord {
	EscalationRecord {
		attempt: 0,
		id,
		subagent_id: call.subagent_id,
		convoy_id: call.convoy_id.clone(),
		convoy_task_id: call.convoy_task_id.clone(),
		branch: call.branch.clone(),
		summary: call.summary.clone(),
		details: call.details.clone(),
		options: call.options.clone(),
		resolved: false,
		resolution: None,
		created_at_secs: 1_700_000_000,
	}
}

fn worker_context() -> SwarmTaskContext {
	let mut ctx = SwarmTaskContext::new_root(1, 4);
	ctx.task_id = Some(17);
	ctx.convoy_id = Some("convoy-9".to_string());
	ctx.convoy_task_id = Some("impl".to_string());
	ctx.branch = Some("loop/task-17".to_string());
	ctx
}

#[test]
fn schema_declares_required_blocker_fields_and_optional_controls() {
	let schema = EscalateBlocker.parameters();
	assert_eq!(EscalateBlocker::NAME, "escalate_blocker");
	let required = schema["required"].as_array().expect("required array");
	assert!(required.contains(&json!("summary")));
	assert!(required.contains(&json!("details")));
	assert!(!required.contains(&json!("options")));
	assert_eq!(schema["properties"]["options"]["type"], json!("array"));
	assert_eq!(
		schema["properties"]["json_output"]["type"],
		json!("boolean")
	);
	assert!(EscalateBlocker.description().contains("immediately ends"));

	let args: EscalateBlockerArgs = serde_json::from_value(json!({
		"summary": "blocked",
		"details": "contract conflict",
		"options": ["ask lead"],
		"json_output": true
	}))
	.expect("full args");
	assert_eq!(args.summary, "blocked");
	assert_eq!(
		args.options.as_deref(),
		Some(["ask lead".to_string()].as_slice())
	);
	assert_eq!(args.json_output, Some(true));

	let minimal: EscalateBlockerArgs =
		serde_json::from_value(json!({"summary": "s", "details": "d"})).expect("minimal args");
	assert!(minimal.options.is_none());
	assert!(minimal.json_output.is_none());
}

#[tokio::test]
async fn host_context_cannot_escalate() {
	let err = escalate_blocker_exec(EscalateBlockerArgs {
		summary: "s".into(),
		details: "d".into(),
		options: None,
		json_output: None,
	})
	.await
	.expect_err("no task-local context");
	assert!(err.to_string().contains("delegated swarm task"), "{err}");
}

#[tokio::test]
async fn escalation_captures_context_and_returns_stop_signal() {
	with_task_workspace(worker_context(), async {
		let seen = Arc::new(Mutex::new(None));
		let seen_writer = Arc::clone(&seen);
		let out = escalate_blocker_exec_with(
			EscalateBlockerArgs {
				summary: "  signature mismatch  ".into(),
				details: "  spec says String; trait requires &str  ".into(),
				options: Some(vec!["  ask lead  ".into(), "  ".into()]),
				json_output: None,
			},
			|call| {
				*seen_writer.lock().unwrap() = Some(call.clone());
				synthetic_record(call, 42)
			},
		)
		.await
		.expect("escalation output");

		let call = seen.lock().unwrap().clone().expect("recorded call");
		assert_eq!(call.subagent_id, Some(17));
		assert_eq!(call.convoy_id.as_deref(), Some("convoy-9"));
		assert_eq!(call.convoy_task_id.as_deref(), Some("impl"));
		assert_eq!(call.branch.as_deref(), Some("loop/task-17"));
		assert_eq!(call.summary, "signature mismatch");
		assert_eq!(call.details, "spec says String; trait requires &str");
		assert_eq!(call.options, vec!["ask lead"]);
		assert!(!call.json_output);

		assert!(out.starts_with(ESCALATION_SIGNAL_PREFIX), "{out}");
		assert!(out.contains("escalation #42"), "{out}");
		assert!(out.contains("signature mismatch"), "{out}");
		assert!(out.contains("Options: ask lead"), "{out}");
		assert!(out.contains("branch=loop/task-17"), "{out}");
	})
	.await;
}

#[tokio::test]
async fn json_output_keeps_prefix_and_serializes_the_record() {
	with_task_workspace(worker_context(), async {
		let out = escalate_blocker_exec_with(
			EscalateBlockerArgs {
				summary: "needs decision".into(),
				details: "two valid designs".into(),
				options: Some(vec!["A".into()]),
				json_output: Some(true),
			},
			|call| synthetic_record(call, 99),
		)
		.await
		.expect("json escalation output");

		assert!(out.starts_with(ESCALATION_SIGNAL_PREFIX), "{out}");
		let payload = out
			.strip_prefix(ESCALATION_SIGNAL_PREFIX)
			.expect("prefix")
			.trim();
		let value: Value = serde_json::from_str(payload).expect("valid JSON record");
		assert_eq!(value["id"], json!(99));
		assert_eq!(value["subagent_id"], json!(17));
		assert_eq!(value["convoy_id"], json!("convoy-9"));
		assert_eq!(value["convoy_task_id"], json!("impl"));
		assert_eq!(value["options"][0], json!("A"));
	})
	.await;
}

#[test]
fn empty_blocker_fields_are_rejected_before_recording() {
	let ctx = worker_context();
	assert!(
		prepare_escalation(
			&ctx,
			EscalateBlockerArgs {
				summary: "   ".into(),
				details: "d".into(),
				options: None,
				json_output: None,
			}
		)
		.is_err()
	);
	assert!(
		prepare_escalation(
			&ctx,
			EscalateBlockerArgs {
				summary: "s".into(),
				details: " ".into(),
				options: None,
				json_output: None,
			}
		)
		.is_err()
	);
}
