//! `delegate_task` tool: arguments, JSON schema, lifecycle dispatch, and delegation entry point.

use std::time::Instant;

use rig::tool::ToolExecutionError;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::loop_v1::{dotenv::Env, swarm::SwarmRole, tools::workspace::current_task_context};

use super::control::{cancel_all_subagents, cancel_subagent, steer_subagent};
use super::report::{self, ReportOptions};
use super::runner::{drive_subagent_execution, run_single_subagent};
use super::spec::{
	SubagentSpec, discard_unspawned_subagent, enqueue_subagent, prepare_subagent,
	prevalidate_batch_specs, spawn_subagent,
};
use super::state::get_subagent_record;

#[derive(Debug, Clone, Default, Deserialize)]
pub struct DelegateTaskArgs {
	/// Action to perform: 'run'/'delegate' (default), 'cancel', 'status'/'list', 'steer', or 'result'
	#[serde(default)]
	pub action: Option<String>,
	/// Target task ID when action is 'cancel', 'steer', or 'result'
	#[serde(default)]
	pub task_id: Option<usize>,
	/// Directive to inject when action is 'steer'
	#[serde(default)]
	pub directive: Option<String>,
	/// Run in background without blocking orchestrator (default: false for single task; recommended for large fan-outs)
	#[serde(default)]
	pub background: Option<bool>,
	/// Status filter when listing tasks ('all', 'running', 'queued', 'completed', 'failed', 'cancelled')
	#[serde(default)]
	pub status_filter: Option<String>,
	/// Maximum records to list (default: 15)
	#[serde(default)]
	pub limit: Option<usize>,
	/// Return structured concise JSON manifest instead of human prose (default: false)
	#[serde(default)]
	pub json_output: Option<bool>,
	/// Concise telemetry without raw prose (default: true for new delegations and status/list, false for result)
	#[serde(default)]
	pub summary_only: Option<bool>,
	/// Focused instructions/prompt for a single subagent (omit if using `tasks`)
	#[serde(default)]
	pub task: Option<String>,
	/// Optional role: `research` (read-only), `polecat`/`engineer` (read/write), or a lead role.
	#[serde(default)]
	pub role: Option<String>,
	/// Optional model override for single task
	#[serde(default)]
	pub model: Option<String>,
	/// Optional max tool-calling turns for single task (default: 120, max: 1000)
	#[serde(default)]
	pub max_turns: Option<usize>,
	/// Optional token budget for single task before graceful synthesis
	#[serde(default)]
	pub max_tokens: Option<u64>,
	/// Optional USD spend cap for single task before graceful synthesis
	#[serde(default)]
	pub max_cost_usd: Option<f64>,
	/// Names that must remain callable after the effective exposure policy is applied.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub required_tools: Vec<String>,
	/// Isolate implementation roles in a fresh Git worktree (default: true).
	#[serde(default)]
	pub worktree: Option<bool>,
	/// Optional workspace paths owned for write access by a single subagent (exact or descendant).
	#[serde(default)]
	pub owns: Option<Vec<String>>,
	/// Optional workspace paths readable by a single subagent (`owns` is implicitly readable; empty = unrestricted).
	#[serde(default)]
	pub reads: Option<Vec<String>>,
	/// Optional tool policy narrowing native tools and selecting permitted MCP tools for single task
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub tool_policy: Option<crate::loop_v1::swarm::types::tool_exposure::TaskToolPolicy>,
	/// Skills to load into a single subagent's instructions, by name
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub skills: Option<Vec<String>>,
	/// Optional array of subtasks to execute concurrently
	#[serde(default)]
	pub tasks: Option<Vec<SubagentSpec>>,
}

pub struct DelegateTask;

impl rig::tool::Tool for DelegateTask {
	const NAME: &'static str = "delegate_task";
	type Error = ToolExecutionError;
	type Args = DelegateTaskArgs;
	type Output = String;

	fn description(&self) -> String {
		"Delegate one task or a parallel batch to role-sandboxed child agents. Supports path scopes, background execution, steering, cancellation, and compact JSON/text status or results.".to_string()
	}

	fn parameters(&self) -> Value {
		json!({
			"type": "object",
			"properties": {
				"action": {
					"type": "string",
					"enum": ["run", "delegate", "cancel", "status", "list", "steer", "result", "land"],
					"description": "Lifecycle action; omitted/run/delegate spawns, result reads output, status/list inspects"
				},
				"task_id": {
					"type": "integer",
					"description": "Task ID for cancel, steer, result or land"
				},
				"directive": {
					"type": "string",
					"description": "Directive for action 'steer'"
				},
				"background": {
					"type": "boolean",
					"description": "Run without blocking (default false)"
				},
				"status_filter": {
					"type": "string",
					"enum": ["all", "running", "queued", "completed", "failed", "cancelled"],
					"description": "Filter for 'list' action"
				},
				"limit": {
					"type": "integer",
					"description": "Max records to list (default: 15)"
				},
				"json_output": {
					"type": "boolean",
					"description": "Structured JSON (default false)"
				},
				"summary_only": {
					"type": "boolean",
					"description": "Concise (default true except result)"
				},
				"task": {
					"type": "string",
					"description": "Task prompt for single subagent"
				},
				"role": {
					"type": "string",
					"enum": ["research", "polecat", "engineer", "convoy_lead", "rig_lead", "analyst", "osint", "quant", "defense", "cyber", "drone", "manufacturing", "hardware", "geopolitics", "legal", "cfo", "collector", "missile", "industry", "loitering", "hunter", "aerial", "maritime", "air_supremacy", "land", "surveillance", "counterintel", "logistics", "infrastructure", "defensive", "radar", "sonar", "stealth", "rust", "python", "small_arms", "munitions", "tactics", "aerospace", "kill_chain", "build_chain", "arsenal_os", "incentives", "first_principles"],
					"description": "Specialists read-only; polecat/engineer read/write; leads orchestrate"
				},
				"model": {
					"type": "string",
					"description": "Model override; blank uses the role default"
				},
				"max_turns": {
					"type": "integer",
					"description": "Max tool-calling turns; 120 by default, 1000 at most"
				},
				"max_tokens": {
					"type": "integer",
					"description": "Token budget before the final synthesis"
				},
				"max_cost_usd": {
					"type": "number",
					"type": "number",
					"description": "USD budget before the final synthesis"
				},
				"required_tools": {
					"type": "array",
					"items": { "type": "string" },
					"description": "Required tool names after exposure narrowing; launch fails if missing"
				},
				"worktree": {
					"type": "boolean",
					"description": "Isolate implementation roles in a fresh Git worktree and commit on completion (default true)"
				},
				"owns": {
					"type": "array",
					"items": { "type": "string" },
					"description": "Crate-relative paths this worker owns for write access (exact or descendant; empty = unrestricted)"
				},
				"reads": {
					"type": "array",
					"items": { "type": "string" },
					"description": "Crate-relative paths this worker may read (`owns` is readable; empty = unrestricted)"
				},
				"tool_policy": {
					"type": "object",
					"description": "Narrows native tools and selects permitted MCP tools",
					"properties": {
						"native_tools": { "type": "array", "items": { "type": "string" } },
						"mcp_tools": { "type": "array", "items": { "type": "string" } }
					}
				},
				"skills": {
					"type": "array",
					"items": { "type": "string" },
					"description": "Skills to load"
				},
				"tasks": {
					"type": "array",
					"description": "Batch of concurrent subtasks to execute",
					"items": {
						"type": "object",
						"required": ["prompt"],
						"properties": {
							"prompt": { "type": "string", "description": "Subtask prompt" },
							"role": { "type": "string", "enum": ["research", "polecat", "engineer", "convoy_lead", "rig_lead", "analyst", "osint", "quant", "defense", "cyber", "drone", "manufacturing", "hardware", "geopolitics", "legal", "cfo", "collector", "missile", "industry", "loitering", "hunter", "aerial", "maritime", "air_supremacy", "land", "surveillance", "counterintel", "logistics", "infrastructure", "defensive", "radar", "sonar", "stealth", "rust", "python", "small_arms", "munitions", "tactics", "aerospace", "kill_chain", "build_chain", "arsenal_os", "incentives", "first_principles"] },
							"model": { "type": "string", "description": "Override; blank uses role default" },
							"max_turns": { "type": "integer", "description": "Max turns (default 120, max 1000)" },
							"max_tokens": { "type": "integer", "description": "Token budget (overrides default)" },
							"max_cost_usd": { "type": "number", "description": "USD cap (overrides default)" },
							"required_tools": {
								"type": "array",
								"items": { "type": "string" },
								"description": "Required exposed tools"
							},
							"worktree": { "type": "boolean", "description": "Worktree isolation (default true)" },
							"owns": {
								"type": "array",
								"items": { "type": "string" },
								"description": "Crate-relative write paths (disjoint across active mutators)"
							},
							"reads": {
								"type": "array",
								"items": { "type": "string" },
								"description": "Crate-relative read paths"
							},
							"tool_policy": {
								"type": "object",
								"description": "Tool policy narrowing",
								"properties": {
									"native_tools": { "type": "array", "items": { "type": "string" } },
									"mcp_tools": { "type": "array", "items": { "type": "string" } }
								}
							},
							"skills": { "type": "array", "items": { "type": "string" }, "description": "Skills to load" }
						}
					}
				}
			}
		})
	}

	async fn call(
		&self,
		_ctx: &mut rig::tool::ToolContext,
		args: Self::Args,
	) -> Result<Self::Output, Self::Error> {
		let is_control_action = matches!(
			args.action.as_deref(),
			Some("cancel" | "steer" | "result" | "status" | "list" | "land")
		);
		if !is_control_action {
			enforce_orchestration_depth()?;
		}
		delegate_task_exec(with_lifecycle_read_defaults(args)).await
	}
}

/// The native tool applies the concise default to status/list reads at the tool boundary.
/// Result reads remain full by default. Explicit `summary_only` values are always preserved.
fn with_lifecycle_read_defaults(mut args: DelegateTaskArgs) -> DelegateTaskArgs {
	if args.summary_only.is_none() && matches!(args.action.as_deref(), Some("status" | "list"))
	{
		args.summary_only = Some(true);
	}
	args
}

/// Apply the registry's `can_orchestrate(role, depth)` gate at the tool boundary too, so a
/// hand-invoked tool cannot spawn workers that the sandbox would never have exposed.
///
/// Root/Mayor invocations carry no task-local swarm context and remain allowed. Inside a
/// child task the role comes from that worker's registry record; when no record is present
/// the lead role is assumed because this tool is only mounted on lead tool surfaces.
fn enforce_orchestration_depth() -> Result<(), ToolExecutionError> {
	let Some(ctx) = current_task_context() else {
		return Ok(());
	};
	let role = ctx
		.task_id
		.and_then(get_subagent_record)
		.map(|record| SwarmRole::parse(&record.role))
		.unwrap_or(SwarmRole::ConvoyLead);
	if role.can_orchestrate(ctx.depth, ctx.max_depth) {
		return Ok(());
	}
	Err(ToolExecutionError::other(format!(
		"role {} cannot delegate at depth {}/{}; escalate or finish this task instead",
		role.as_str(),
		ctx.depth,
		ctx.max_depth
	)))
}

pub(super) async fn delegate_task_exec(
	mut args: DelegateTaskArgs,
) -> Result<String, ToolExecutionError> {
	// Lifecycle list/status helpers also default to concise output for direct callers.
	if matches!(args.action.as_deref(), Some("status" | "list")) && args.summary_only.is_none()
	{
		args.summary_only = Some(true);
	}

	let report_opts = ReportOptions {
		json_output: args.json_output.unwrap_or(false),
		summary_only: args.summary_only.unwrap_or(false),
	};

	// 0. Subagent life-cycle actions (cancel / status / list / steer / result) — do not require API env.
	if let Some(act) = args.action.as_deref() {
		match act {
			"land" => return super::landing::land_delegate_task(args.task_id).await,
			"cancel" => {
				if let Some(id) = args.task_id {
					let cancelled = cancel_subagent(id);
					if cancelled {
						return Ok(format!("subagent task #{id} cancellation signal sent"));
					} else {
						return Ok(format!(
							"subagent task #{id} not found or already completed"
						));
					}
				} else {
					let count = cancel_all_subagents();
					return Ok(format!(
						"sent cancellation signal to {count} active/queued subagent(s)"
					));
				}
			}
			"steer" => {
				let id = args.task_id.ok_or_else(|| {
					ToolExecutionError::other("task_id is required for action 'steer'")
				})?;
				let directive = args.directive.as_deref().ok_or_else(|| {
					ToolExecutionError::other("directive is required for action 'steer'")
				})?;
				match steer_subagent(id, directive) {
					Ok(msg) => return Ok(msg),
					Err(err) => return Err(ToolExecutionError::other(err)),
				}
			}
			"result" => {
				let id = args.task_id.ok_or_else(|| {
					ToolExecutionError::other("task_id is required for action 'result'")
				})?;
				return report::result(id, report_opts);
			}
			"status" | "list" => {
				return report::status(args.status_filter.as_deref(), args.limit, report_opts);
			}
			_ => {}
		}
	}
	// New delegations default to concise parent-facing output; action=result above retains
	// the explicit full-transcript escape hatch. This avoids injecting every worker transcript
	// into the orchestrator context while preserving complete telemetry in each manifest.
	let report_opts = ReportOptions {
		summary_only: args.summary_only.unwrap_or(true),
		..report_opts
	};

	let env = Env::new().map_err(|e| ToolExecutionError::other(format!("env error: {e}")))?;

	// 1. Parallel batch delegation
	if let Some(tasks) = args.tasks
		&& !tasks.is_empty()
	{
		let is_background = args.background.unwrap_or(false);
		prevalidate_batch_specs(&tasks)?;

		let mut prepared_launches = Vec::with_capacity(tasks.len());
		for spec in tasks {
			match prepare_subagent(spec, is_background) {
				Ok(launch) => prepared_launches.push(launch),
				Err(err) => {
					for prev in prepared_launches {
						let _ = discard_unspawned_subagent(prev, "batch preparation aborted");
					}
					return Err(err);
				}
			}
		}

		if is_background {
			let mut task_ids = Vec::with_capacity(prepared_launches.len());
			for launch in prepared_launches {
				task_ids.push(spawn_subagent(launch, &env));
			}
			return report::background_batch(&task_ids, report_opts);
		}

		let start = Instant::now();
		let task_count = prepared_launches.len();

		let futures = prepared_launches
			.into_iter()
			.enumerate()
			.map(|(idx, launch)| {
				let env_clone = env.clone();
				async move {
					let res = drive_subagent_execution(launch.prepared, &env_clone).await;
					(idx + 1, res)
				}
			});

		let results = futures::future::join_all(futures).await;
		let duration = start.elapsed();

		return report::parallel_report(task_count, duration, results, report_opts);
	}

	// 2. Single subagent delegation
	let task_prompt = args
		.task
		.as_deref()
		.map(str::trim)
		.filter(|s| !s.is_empty())
		.ok_or_else(|| {
			ToolExecutionError::other(
				"either `task` (single) or `tasks` (parallel) must be provided",
			)
		})?;

	let spec = SubagentSpec {
		prompt: task_prompt.to_string(),
		role: args.role,
		model: args.model,
		max_turns: args.max_turns,
		max_tokens: args.max_tokens,
		max_cost_usd: args.max_cost_usd,
		worktree: args.worktree,
		owns: args.owns,
		reads: args.reads,
		convoy_assignment: None,
		autonomy: None,
		tool_policy: args.tool_policy,
		required_tools: args.required_tools,
		skills: args.skills.unwrap_or_default(),
	};

	let is_background = args.background.unwrap_or(false);
	if is_background {
		let task_id = enqueue_subagent(spec, &env)?;
		return report::background_single(task_id, report_opts);
	}

	let start = Instant::now();
	let exec = run_single_subagent(spec, &env).await?;
	let elapsed = start.elapsed();

	report::single_result(&exec, elapsed, report_opts)
}

#[cfg(test)]
mod tests {
	use super::*;
	use serde_json::json;

	#[test]
	fn lifecycle_defaults_match_the_public_result_contract() {
		for action in ["status", "list"] {
			let args: DelegateTaskArgs =
				serde_json::from_value(json!({ "action": action })).expect("args");
			assert_eq!(
				with_lifecycle_read_defaults(args).summary_only,
				Some(true),
				"action={action}"
			);
		}
		let result: DelegateTaskArgs =
			serde_json::from_value(json!({ "action": "result" })).expect("args");
		assert_eq!(with_lifecycle_read_defaults(result).summary_only, None);
		for requested in [false, true] {
			let explicit: DelegateTaskArgs = serde_json::from_value(json!({
				"action": "result",
				"summary_only": requested
			}))
			.expect("args");
			assert_eq!(
				with_lifecycle_read_defaults(explicit).summary_only,
				Some(requested)
			);
		}
		let spawn: DelegateTaskArgs =
			serde_json::from_value(json!({ "task": "work" })).expect("args");
		assert_eq!(with_lifecycle_read_defaults(spawn).summary_only, None);
	}

	/// `parameters()` encoded byte length before the nested `tasks.items` prose was tersed.
	/// What the specialist names cost in the two role enums: the eleven of the first batch, the
	/// four asked for on 2026-12-06 after them, and the two asked for on 2026-12-05 after
	/// those. The ceiling was re-based by those and by nothing else.
	const PRECOMPRESSION_PARAMETERS_BYTES: usize = 4119;
	const NAMES_BYTES: usize = 498;

	#[test]
	fn batch_item_schema_is_terse_but_keeps_every_field_and_top_level_guidance() {
		let params = <DelegateTask as rig::tool::Tool>::parameters(&DelegateTask);
		let encoded = serde_json::to_string(&params).expect("serializable schema");
		let ceiling = PRECOMPRESSION_PARAMETERS_BYTES + NAMES_BYTES;
		assert!(
			encoded.len() < ceiling,
			"schema grew: {} >= {ceiling}",
			encoded.len()
		);
		assert!(
			!encoded.contains("$ref"),
			"provider compatibility requires inline schemas"
		);

		let tasks = &params["properties"]["tasks"];
		assert_eq!(
			tasks["description"],
			json!("Batch of concurrent subtasks to execute")
		);
		let item = &tasks["items"];
		assert_eq!(item["type"], "object");
		assert_eq!(item["required"], json!(["prompt"]));
		let mut roles: Vec<&str> = vec!["research", "polecat", "engineer"];
		roles
			.extend_from_slice(&crate::loop_v1::swarm::role_launch::CANONICAL_ROLE_NAMES[2..]);
		assert_eq!(item["properties"]["role"]["enum"], json!(roles));
		for field in [
			"prompt",
			"role",
			"model",
			"max_turns",
			"max_tokens",
			"max_cost_usd",
			"required_tools",
			"worktree",
			"owns",
			"reads",
			"tool_policy",
			"skills",
		] {
			assert!(item["properties"].get(field).is_some(), "missing `{field}`");
			if field != "role" {
				assert!(
					item["properties"][field]["description"]
						.as_str()
						.is_some_and(|description| !description.is_empty()),
					"`{field}` lost its description"
				);
			}
		}
		assert_eq!(
			params["properties"]["owns"]["description"],
			json!(
				"Crate-relative paths this worker owns for write access (exact or descendant; empty = unrestricted)"
			)
		);
		assert!(
			params["properties"]["skills"]["type"] == json!("array"),
			"a single task names skills too"
		);
		assert_eq!(
			params["properties"]["action"]["enum"],
			json!([
				"run", "delegate", "cancel", "status", "list", "steer", "result", "land"
			])
		);
		println!(
			"delegate_task parameters JSON: ceiling {} -> {} bytes ({} to spare)",
			PRECOMPRESSION_PARAMETERS_BYTES + NAMES_BYTES,
			encoded.len(),
			ceiling - encoded.len()
		);
	}
}
