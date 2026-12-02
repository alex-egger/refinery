//! Create/formula argument handling for `swarm_orchestrate`.
//!
//! Keeps Convoy construction out of the big action dispatcher so both the
//! native tool and TUI slash commands share one validated creation path.

use super::{
	contract::{AutonomyEnvelope, validate_no_amplification},
	convoy::{ConvoyTaskSpec, create_convoy},
	formulas::instantiate_formula,
	orchestrate::SwarmOrchestrateArgs,
};
use crate::loop_v1::tools::workspace::current_task_context;

/// Validate every explicit task envelope against the caller's frozen launch policy before any
/// Convoy is created. Dispatch remains the authoritative second gate.
fn validate_against_parent(
	tasks: &[ConvoyTaskSpec],
	parent: Option<&AutonomyEnvelope>,
) -> Result<(), String> {
	let Some(parent) = parent else {
		return Ok(());
	};
	if !parent.may_delegate {
		return Err(
			"parent autonomy forbids Convoy creation; finish this task or escalate instead"
				.to_string(),
		);
	}
	if parent.max_turns == Some(0) {
		return Err("parent autonomy max_turns must be greater than zero".to_string());
	}
	for task in tasks {
		let id = task.id.trim();
		if let Some(requested) = &task.autonomy {
			validate_no_amplification(Some(parent), Some(requested))
				.map_err(|error| format!("convoy task `{id}`: {error}"))?;
		}
		let cap = task
			.autonomy
			.and_then(|envelope| envelope.max_turns)
			.or(parent.max_turns);
		if let (Some(cap), Some(explicit)) = (cap, task.max_turns)
			&& explicit > cap
		{
			return Err(format!(
				"convoy task `{id}`: max_turns {explicit} exceeds autonomy cap {cap}"
			));
		}
	}
	Ok(())
}

/// Under a persisted parent envelope, neutral Convoy defaults would reintroduce the parent's
/// (or a wider default) turn budget at dispatch. Persist the parent policy instead so dispatch
/// can only narrow it.
fn inherit_parent_autonomy(tasks: &mut [ConvoyTaskSpec], parent: Option<&AutonomyEnvelope>) {
	if let Some(parent) = parent {
		for task in tasks {
			if task.autonomy.is_none() {
				task.autonomy = Some(*parent);
			}
		}
	}
}
fn inherit_parent_tool_policy(
	tasks: &mut [ConvoyTaskSpec],
	parent: Option<&super::types::tool_exposure::TaskToolPolicy>,
) {
	if let Some(parent) = parent {
		for task in tasks {
			task.tool_policy = super::types::tool_exposure::narrow_child_policy(
				Some(parent),
				task.tool_policy.take(),
			);
		}
	}
}

fn required_field<'a>(value: Option<&'a str>, name: &str) -> Result<&'a str, String> {
	value
		.map(str::trim)
		.filter(|value| !value.is_empty())
		.ok_or_else(|| format!("`{name}` is required for create/formula"))
}

/// Create a Convoy from explicit `tasks` or from a named built-in `formula`,
/// then render/dispatch the result through the shared create finalizer.
pub(crate) async fn run(args: &SwarmOrchestrateArgs) -> Result<String, String> {
	let title = required_field(args.title.as_deref(), "title")?;
	let goal = required_field(args.goal.as_deref(), "goal")?;

	let mut tasks = match args.tasks.clone() {
		Some(tasks) => tasks,
		None => {
			let formula = required_field(args.formula.as_deref(), "formula")?;
			instantiate_formula(
				formula,
				goal,
				args.targets.as_deref().unwrap_or_default(),
				args.acceptance_filter.clone(),
			)?
		}
	};

	// Legacy swarm tasks carry only `max_depth` in their task-local context. Synthesize the old
	// neutral envelope from it so Convoy children are frozen at the caller's depth instead of
	// silently inheriting the global ceiling. A task with no context at all is still unconstrained.
	let parent_ctx = current_task_context();
	let parent_autonomy = parent_ctx.as_ref().map(|ctx| {
		ctx.autonomy.unwrap_or(AutonomyEnvelope {
			max_depth: ctx.max_depth,
			..AutonomyEnvelope::default()
		})
	});
	let parent_tool_policy = parent_ctx.as_ref().and_then(|ctx| ctx.tool_policy.as_ref());
	validate_against_parent(&tasks, parent_autonomy.as_ref())?;
	inherit_parent_autonomy(&mut tasks, parent_autonomy.as_ref());
	inherit_parent_tool_policy(&mut tasks, parent_tool_policy);

	let convoy = create_convoy(title, goal, tasks)?;
	super::orchestrate_create::finish_create(
		convoy,
		args.dispatch.unwrap_or(true),
		args.json_output.unwrap_or(false),
	)
	.await
}

#[cfg(test)]
mod tests {
	use super::*;
	use serde_json::{Value, json};

	fn payload(value: Value) -> SwarmOrchestrateArgs {
		serde_json::from_value(value).expect("valid swarm orchestrate args")
	}

	#[tokio::test]
	async fn create_requires_title_and_goal() {
		let base = json!({"action": "create", "tasks": [{"id": "t", "title": "Task", "prompt": "do it"}]});
		let mut args = payload(base.clone());
		assert!(run(&args).await.unwrap_err().contains("`title`"));
		args = payload(
			json!({"action": "create", "title": "T", "tasks": [{"id": "t", "title": "Task", "prompt": "do it"}]}),
		);
		assert!(run(&args).await.unwrap_err().contains("`goal`"));
	}

	#[tokio::test]
	async fn create_without_tasks_or_formula_is_rejected() {
		let args = payload(json!({"action": "create", "title": "T", "goal": "G"}));
		assert!(run(&args).await.unwrap_err().contains("`formula`"));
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
				{"id": "a", "title": "A", "prompt": "first"},
				{"id": "b", "title": "B", "prompt": "second", "depends_on": ["a"]}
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
		use crate::loop_v1::tools::workspace::{SwarmTaskContext, with_task_workspace};

		let parent =
			SwarmTaskContext::new_root(1, 4).with_autonomy(parent_envelope(4, false, 6));
		let args = create_args(json!({"id": "a", "title": "A", "prompt": "do it"}));
		let err = with_task_workspace(parent, run(&args))
			.await
			.expect_err("non-delegating parent cannot create a Convoy");
		assert!(
			err.contains("parent autonomy forbids Convoy creation"),
			"{err}"
		);
	}

	#[tokio::test]
	async fn convoy_creation_rejects_amplified_autonomy_and_turns_and_inherits_parent() {
		use crate::loop_v1::tools::workspace::{SwarmTaskContext, with_task_workspace};

		let parent =
			|| SwarmTaskContext::new_root(1, 2).with_autonomy(parent_envelope(2, true, 5));

		let widened_depth = create_args(json!({
			"id": "a", "title": "A", "prompt": "do it",
			"autonomy": {"max_depth": 4, "may_delegate": true, "max_turns": 5}
		}));
		let err = with_task_workspace(parent(), run(&widened_depth))
			.await
			.expect_err("child cannot widen parent depth");
		assert!(err.contains("exceeds parent max_depth"), "{err}");

		let widened_turns = create_args(json!({
			"id": "a", "title": "A", "prompt": "do it",
			"max_turns": 9
		}));
		let err = with_task_workspace(parent(), run(&widened_turns))
			.await
			.expect_err("child cannot widen parent turn cap");
		assert!(err.contains("exceeds autonomy cap 5"), "{err}");

		let narrowed = create_args(json!({
			"id": "a", "title": "A", "prompt": "do it",
			"max_turns": 3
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
		use crate::loop_v1::tools::workspace::{SwarmTaskContext, with_task_workspace};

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
		use crate::loop_v1::swarm::contract::validate_no_amplification;
		use crate::loop_v1::tools::workspace::{SwarmTaskContext, with_task_workspace};

		// No envelope: the caller is a legacy task whose only frozen policy is max_depth.
		let legacy = || SwarmTaskContext::new_root(1, 2);
		let args = create_args(json!({
			"id": "a", "title": "A", "prompt": "do it",
			"max_turns": 3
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
		assert!(reset.contains("exceeds parent max_depth"), "{reset}");

		// The same legacy depth is applied as a real validation gate at creation time.
		let widened = create_args(json!({
			"id": "a", "title": "A", "prompt": "do it",
			"autonomy": {"max_depth": 4, "may_delegate": true, "max_turns": 3}
		}));
		let err = with_task_workspace(legacy(), run(&widened))
			.await
			.expect_err("legacy depth must not be amplifiable");
		assert!(err.contains("exceeds parent max_depth"), "{err}");
	}
	#[tokio::test]
	async fn convoy_creation_inherits_and_narrows_parent_tool_policy() {
		use crate::loop_v1::swarm::types::tool_exposure::TaskToolPolicy;
		use crate::loop_v1::tools::workspace::{SwarmTaskContext, with_task_workspace};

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
}
