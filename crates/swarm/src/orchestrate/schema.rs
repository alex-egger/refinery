//! `rig::tool::Tool` implementation and JSON schema for `swarm_orchestrate`.

use refinery_base::tool_impl;
use rig::tool::ToolExecutionError;
use serde_json::json;

use super::{args::SwarmOrchestrateArgs, dispatch::handle_swarm_orchestrate};
use refinery_base::role_launch::{CANONICAL_ROLE_NAMES, ROLE_ALIASES};

pub struct SwarmOrchestrate;

tool_impl! {
	SwarmOrchestrate {
		name: "swarm_orchestrate",
		args: SwarmOrchestrateArgs,
		description: "Manage Git-native Convoys, worktrees, Refinery merges, escalations, health, config, integration status, and process-local schedulers. Read output is compact by default; summary_only:false gives full detail. `prune` and `config` are Mayor-only.",
		parameters: {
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
									"local_orchestration": { "type": "boolean", "description": "Offer the local model delegate_task, swarm_orchestrate and escalate_blocker (about 3,500 tokens a turn)" },
									"mayor_mcp_allowlist": { "type": "array", "items": { "type": "string" } }
					,
									"worker_mcp_ceiling": { "type": "array", "items": { "type": "string" } }
								}
							})
		},
		call: args => handle_swarm_orchestrate(args)
					.await
					.map_err(ToolExecutionError::other),
	}
}

#[cfg(test)]
mod tests;
