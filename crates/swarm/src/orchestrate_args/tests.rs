use super::*;
use serde_json::{Value, json};

fn payload(value: Value) -> SwarmOrchestrateArgs {
	serde_json::from_value(value).expect("valid swarm orchestrate args")
}

#[tokio::test]
async fn create_requires_title_and_goal() {
	let base = json!({"action": "create", "tasks": [{"id": "t", "title": "Task", "prompt": "do it"}]});
	let mut args = payload(base.clone());
	assert!(
		run(&args)
			.await
			.unwrap_err()
			.to_string()
			.contains("`title`")
	);
	args = payload(
		json!({"action": "create", "title": "T", "tasks": [{"id": "t", "title": "Task", "prompt": "do it"}]}),
	);
	assert!(run(&args).await.unwrap_err().to_string().contains("`goal`"));
}

#[tokio::test]
async fn create_without_tasks_or_formula_is_rejected() {
	let args = payload(json!({"action": "create", "title": "T", "goal": "G"}));
	assert!(
		run(&args)
			.await
			.unwrap_err()
			.to_string()
			.contains("`formula`")
	);
}

#[tokio::test]
async fn formula_expands_into_convoy_without_dispatch() {
	let args = payload(json!({
		"action": "formula",
		"formula": "recon-plan-execute",
		"title": "T",
		"goal": "G",
		"targets": ["src/lib.rs"],
		"dispatch": false,
		"json_output": true
	}));
	let output = run(&args).await.expect("formula convoy");
	let value: Value = serde_json::from_str(&output).expect("json output");
	assert_eq!(value["convoy"]["title"], "T");
	assert_eq!(value["convoy"]["goal"], "G");
	assert_eq!(value["convoy"]["tasks"].as_array().unwrap().len(), 2);
	assert_eq!(value["dispatch"], "not requested");
}

#[tokio::test]
async fn explicit_tasks_take_precedence_and_validate_dag() {
	let args = payload(json!({
		"action": "create",
		"title": "T",
		"goal": "G",
		"dispatch": false,
		"json_output": true,
		"tasks": [
			{"id": "a", "title": "A", "prompt": "first", "touch_paths": ["src/a.rs"]},
			{"id": "b", "title": "B", "prompt": "second", "depends_on": ["a"], "touch_paths": ["src/b.rs"]}
		]
	}));
	let output = run(&args).await.expect("explicit convoy");
	let value: Value = serde_json::from_str(&output).expect("json output");
	let tasks = value["convoy"]["tasks"].as_array().unwrap();
	assert_eq!(tasks.len(), 2);
	assert_eq!(tasks[1]["id"], "b");
	assert_eq!(tasks[1]["depends_on"][0], "a");
}

fn parent_envelope(max_depth: usize, may_delegate: bool, cap: usize) -> AutonomyEnvelope {
	AutonomyEnvelope {
		max_depth,
		may_delegate,
		max_turns: Some(cap),
	}
}

fn create_args(task: Value) -> SwarmOrchestrateArgs {
	payload(json!({
		"action": "create",
		"title": "T",
		"goal": "G",
		"dispatch": false,
		"json_output": true,
		"tasks": [task],
	}))
}

#[tokio::test]
async fn parent_without_delegation_refuses_convoy_creation() {
	use refinery_tools::workspace::{SwarmTaskContext, with_task_workspace};

	let parent = SwarmTaskContext::new_root(1, 4).with_autonomy(parent_envelope(4, false, 6));
	let args = create_args(json!({"id": "a", "title": "A", "prompt": "do it"}));
	let err = with_task_workspace(parent, run(&args))
		.await
		.expect_err("non-delegating parent cannot create a Convoy");
	assert!(
		err.to_string()
			.contains("parent autonomy forbids Convoy creation"),
		"{err}"
	);
}

#[tokio::test]
async fn convoy_creation_rejects_amplified_autonomy_and_turns_and_inherits_parent() {
	use refinery_tools::workspace::{SwarmTaskContext, with_task_workspace};

	let parent =
		|| SwarmTaskContext::new_root(1, 2).with_autonomy(parent_envelope(2, true, 5));

	let widened_depth = create_args(json!({
		"id": "a", "title": "A", "prompt": "do it",
		"autonomy": {"max_depth": 4, "may_delegate": true, "max_turns": 5}
	}));
	let err = with_task_workspace(parent(), run(&widened_depth))
		.await
		.expect_err("child cannot widen parent depth");
	assert!(
		err.to_string().contains("exceeds parent max_depth"),
		"{err}"
	);

	let widened_turns = create_args(json!({
		"id": "a", "title": "A", "prompt": "do it",
		"max_turns": 9
	}));
	let err = with_task_workspace(parent(), run(&widened_turns))
		.await
		.expect_err("child cannot widen parent turn cap");
	assert!(err.to_string().contains("exceeds autonomy cap 5"), "{err}");

	let narrowed = create_args(json!({
		"id": "a", "title": "A", "prompt": "do it",
		"max_turns": 3, "touch_paths": ["src/a.rs"]
	}));
	let output = with_task_workspace(parent(), run(&narrowed))
		.await
		.expect("narrowing is allowed");
	let value: Value = serde_json::from_str(&output).expect("json output");
	assert_eq!(value["convoy"]["tasks"][0]["max_turns"], 3);
	assert_eq!(value["convoy"]["tasks"][0]["autonomy"]["max_turns"], 5);
	assert_eq!(value["convoy"]["tasks"][0]["autonomy"]["max_depth"], 2);
}

#[tokio::test]
async fn formula_convoy_under_parent_persists_parent_autonomy() {
	use refinery_tools::workspace::{SwarmTaskContext, with_task_workspace};

	let args = payload(json!({
		"action": "formula",
		"formula": "recon-plan-execute",
		"title": "T",
		"goal": "G",
		"targets": ["src/lib.rs"],
		"dispatch": false,
		"json_output": true
	}));
	let output = with_task_workspace(
		SwarmTaskContext::new_root(1, 4).with_autonomy(parent_envelope(4, true, 100)),
		run(&args),
	)
	.await
	.expect("formula under parent");
	let value: Value = serde_json::from_str(&output).expect("json output");
	for task in value["convoy"]["tasks"].as_array().expect("tasks") {
		assert_eq!(task["autonomy"]["max_turns"], 100);
	}
}

#[tokio::test]
async fn legacy_parent_context_persists_max_depth_and_blocks_ceiling_reset() {
	use crate::contract::validate_no_amplification;
	use refinery_tools::workspace::{SwarmTaskContext, with_task_workspace};

	// No envelope: the caller is a legacy task whose only frozen policy is max_depth.
	let legacy = || SwarmTaskContext::new_root(1, 2);
	let args = create_args(json!({
		"id": "a", "title": "A", "prompt": "do it",
		"max_turns": 3, "touch_paths": ["src/a.rs"]
	}));
	let output = with_task_workspace(legacy(), run(&args))
		.await
		.expect("legacy convoy");
	let value: Value = serde_json::from_str(&output).expect("json output");
	let persisted = value["convoy"]["tasks"][0]["autonomy"].clone();
	assert_eq!(persisted["max_depth"], 2);
	assert_eq!(persisted["may_delegate"], true);
	assert!(persisted["max_turns"].is_null());
	assert_eq!(value["convoy"]["tasks"][0]["max_turns"], 3);

	let persisted: AutonomyEnvelope =
		serde_json::from_value(persisted).expect("persisted envelope");
	let reset =
		validate_no_amplification(Some(&persisted), Some(&AutonomyEnvelope::default()))
			.expect_err("a later request cannot reset to the default ceiling");
	assert!(
		reset.to_string().contains("exceeds parent max_depth"),
		"{reset}"
	);

	// The same legacy depth is applied as a real validation gate at creation time.
	let widened = create_args(json!({
		"id": "a", "title": "A", "prompt": "do it",
		"autonomy": {"max_depth": 4, "may_delegate": true, "max_turns": 3}
	}));
	let err = with_task_workspace(legacy(), run(&widened))
		.await
		.expect_err("legacy depth must not be amplifiable");
	assert!(
		err.to_string().contains("exceeds parent max_depth"),
		"{err}"
	);
}
#[tokio::test]
async fn convoy_creation_inherits_and_narrows_parent_tool_policy() {
	use crate::tool_exposure::TaskToolPolicy;
	use refinery_tools::workspace::{SwarmTaskContext, with_task_workspace};

	let parent_policy = TaskToolPolicy {
		native_tools: Some(vec!["read_file".into(), "grep".into()]),
		mcp_tools: Some(vec!["time".into()]),
	};

	let mut parent_ctx = SwarmTaskContext::new_root(1, 3);
	parent_ctx.tool_policy = Some(parent_policy);

	let args = create_args(json!({
		"id": "child",
		"title": "Child task",
		"prompt": "do work",
		"touch_paths": ["src/child.rs"],
		"tool_policy": {
			"native_tools": ["read_file", "write_file"],
			"mcp_tools": ["time", "ddgs"]
		}
	}));

	let output = with_task_workspace(parent_ctx, run(&args))
		.await
		.expect("convoy creation succeeds with narrowed policy");
	let value: Value = serde_json::from_str(&output).expect("json output");
	let task = &value["convoy"]["tasks"][0];

	assert_eq!(task["tool_policy"]["native_tools"], json!(["read_file"]));
	assert_eq!(task["tool_policy"]["mcp_tools"], json!(["time"]));
}
