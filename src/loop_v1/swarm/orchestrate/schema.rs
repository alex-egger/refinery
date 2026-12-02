//! `rig::tool::Tool` implementation and JSON schema for `swarm_orchestrate`.

use rig::tool::{Tool, ToolContext, ToolExecutionError};
use serde_json::{Value, json};

use super::{args::SwarmOrchestrateArgs, dispatch::handle_swarm_orchestrate};
use crate::loop_v1::swarm::role_launch::{CANONICAL_ROLE_NAMES, ROLE_ALIASES};

pub struct SwarmOrchestrate;

impl Tool for SwarmOrchestrate {
	const NAME: &'static str = "swarm_orchestrate";
	type Error = ToolExecutionError;
	type Args = SwarmOrchestrateArgs;
	type Output = String;

	fn description(&self) -> String {
		"Manage Git-native Convoys, worktrees, Refinery merges, escalations, health, config, integration status, and process-local schedulers. Read output is compact by default; summary_only:false gives full detail. `prune` and `config` are Mayor-only.".to_string()
	}

	fn parameters(&self) -> Value {
		let role_enum: Vec<&str> = ROLE_ALIASES.iter().map(|(alias, _)| *alias).collect();
		let role_aliases = ROLE_ALIASES
			.iter()
			.filter(|(alias, role)| *alias != role.as_str())
			.map(|(alias, _)| *alias)
			.collect::<Vec<_>>()
			.join(", ");
		let role_description = format!(
			"Task role: canonical {}; aliases {}. Omitted/blank defaults to polecat; unknown values are rejected.",
			CANONICAL_ROLE_NAMES.join(", "),
			role_aliases
		);
		json!({
					"type": "object",
					"required": ["action"],
					"properties": {
						"action": {
							"type": "string",
							"enum": ["create", "formula", "formulas", "list", "show", "dispatch", "refinery", "escalations", "resolve_escalation", "health", "worktrees", "prune", "config", "scheduler", "status"]
						},
						"convoy_id": { "type": "string", "description": "Convoy ID for show/dispatch/refinery and scheduler controls; optional for scheduler status (e.g. convoy-1)" },
						"scheduler_action": { "type": "string", "enum": ["status", "pause", "resume", "start"], "description": "Scheduler operation (defaults to status); mutations require convoy_id, status may list all" },
						"title": { "type": "string" },
						"goal": { "type": "string", "description": "Overall Convoy or formula goal" },
						"tasks": {
							"type": "array",
							"description": "DAG task specifications for action=create",
							"items": {
								"type": "object",
								"required": ["id", "prompt"],
								"properties": {
									"id": { "type": "string" },
									"title": { "type": "string" },
									"prompt": { "type": "string" },
									"role": {
										"type": "string",
										"enum": role_enum,
										"description": role_description
									},
									"depends_on": { "type": "array", "items": { "type": "string" } },
									"touch_paths": { "type": "array", "items": { "type": "string" }, "description": "Exclusive file/directory scopes for engineers" },
									"acceptance_filter": { "type": "string" },
									"model": { "type": "string" },
									"max_turns": { "type": "integer", "minimum": 1 },
									"contract": {
										"type": "object",
										"description": "Optional task contract; defaults derive from title and acceptance filter",
										"properties": {
											"objective": { "type": "string" },
											"acceptance": { "type": "array", "items": { "type": "string" } }
										}
									},
									"autonomy": {
										"type": "object",
										"description": "Optional delegation limits; defaults: depth 8, delegation allowed, no turn cap",
										"properties": {
											"max_depth": { "type": "integer", "minimum": 1, "maximum": 8 },
											"may_delegate": { "type": "boolean" },
											"max_turns": { "type": "integer", "minimum": 1 }
										}
									}
									,
									"tool_policy": {
										"type": "object",
										"description": "Optional native/MCP tool allowlists; may only narrow access",
										"properties": {
											"native_tools": { "type": "array", "items": { "type": "string" } },
											"mcp_tools": { "type": "array", "items": { "type": "string" } }
										}
									}
								}
							}
						},
						"formula": { "type": "string", "description": "Built-in formula name" },
						"targets": { "type": "array", "items": { "type": "string" } },
						"acceptance_filter": { "type": "string" },
						"dispatch": { "type": "boolean", "description": "Dispatch first wave after create/formula (default true)" },
						"prune": { "type": "boolean", "description": "Prune merged worktrees (default true)" },
						"escalation_id": { "type": "integer" },
						"resolution": { "type": "string" },
						"requeue": { "type": "boolean" },
						"unresolved_only": { "type": "boolean" },
						"force": { "type": "boolean", "description": "Required to prune dirty or Refinery worktrees" },
						"json_output": { "type": "boolean" },
						"summary_only": { "type": "boolean", "description": "Compact read output (default true); false gives full detail" },
						"mode": { "type": "string", "enum": ["standard", "mayor"] },
				"max_depth": { "type": "integer", "minimum": 1, "maximum": 8 },
						"auto_worktree": { "type": "boolean" },
						"auto_refinery": { "type": "boolean" },
						"max_refinery_retries": { "type": "integer" },
						"witness_enabled": { "type": "boolean" },
						"mayor_mcp_allowlist": { "type": "array", "items": { "type": "string" } }
		,
						"worker_mcp_ceiling": { "type": "array", "items": { "type": "string" } }
					}
				})
	}

	async fn call(
		&self,
		_ctx: &mut ToolContext,
		args: Self::Args,
	) -> Result<Self::Output, Self::Error> {
		handle_swarm_orchestrate(args)
			.await
			.map_err(ToolExecutionError::other)
	}
}

#[cfg(test)]
mod tests {
	use rig::tool::Tool;

	use super::*;

	#[test]
	fn tasks_role_schema_exposes_canonical_names_and_all_aliases() {
		let params = SwarmOrchestrate.parameters();
		let role = &params["properties"]["tasks"]["items"]["properties"]["role"];
		let listed: Vec<&str> = role["enum"]
			.as_array()
			.expect("role enum")
			.iter()
			.map(|value| value.as_str().expect("string enum value"))
			.collect();
		assert_eq!(listed.len(), ROLE_ALIASES.len(), "schema enum is stale");
		for &(alias, _) in ROLE_ALIASES {
			assert!(listed.contains(&alias), "schema enum missing `{alias}`");
		}

		let description = role["description"].as_str().expect("role description");
		for &canonical in CANONICAL_ROLE_NAMES {
			assert!(
				description.contains(canonical),
				"schema description missing canonical `{canonical}`"
			);
		}
		for &(alias, role) in ROLE_ALIASES {
			if alias != role.as_str() {
				assert!(
					description.contains(alias),
					"schema description missing alias `{alias}`"
				);
			}
		}
		assert!(description.contains("defaults to polecat"));
		assert!(description.contains("rejected"));
	}

	#[test]
	fn scheduler_schema_exposes_status_and_control_operations() {
		let params = SwarmOrchestrate.parameters();
		let actions = params["properties"]["action"]["enum"]
			.as_array()
			.expect("action enum");
		assert!(actions.contains(&json!("scheduler")));
		assert_eq!(
			params["properties"]["scheduler_action"]["enum"],
			json!(["status", "pause", "resume", "start"])
		);
		let description = params["properties"]["scheduler_action"]["description"]
			.as_str()
			.expect("scheduler action description");
		assert!(description.contains("defaults to status"));
		assert!(description.contains("require convoy_id"));
		assert!(SwarmOrchestrate.description().contains("process-local"));
	}

	#[test]
	fn schema_advertises_compact_reads_and_status_action() {
		let params = SwarmOrchestrate.parameters();
		let actions = params["properties"]["action"]["enum"]
			.as_array()
			.expect("action enum");
		assert!(actions.contains(&json!("status")));
		assert_eq!(
			params["properties"]["summary_only"]["type"],
			json!("boolean")
		);
		let description = params["properties"]["summary_only"]["description"]
			.as_str()
			.expect("summary_only description");
		assert!(description.contains("default true"));
	}
}
