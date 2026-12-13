//! `escalate_blocker` tool: structured worker escalation with a clean turn-stop signal.
//!
//! The tool is intentionally available only to delegated swarm workers. It records the
//! blocker in the shared [`convoy`] escalation registry using the subagent's task-local
//! lineage (task id, Convoy, Convoy task, and Git branch), then returns text beginning
//! with [`ESCALATION_SIGNAL_PREFIX`] so `BudgetEnforcementHook` stops the child turn
//! immediately instead of burning more completion tokens.

use refinery_base::tool_impl;
use rig::tool::ToolExecutionError;
use serde::Deserialize;
use serde_json::json;

use super::convoy::{EscalationInput, EscalationRecord};
use crate::convoy;
use refinery_budget::ESCALATION_SIGNAL_PREFIX;
use refinery_tools::workspace::{SwarmTaskContext, current_task_context};

/// Arguments accepted by the native `escalate_blocker` tool.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct EscalateBlockerArgs {
	/// Short, decision-oriented statement of the blocker.
	pub summary: String,
	/// Full context: what was attempted, the contradiction, and why it cannot be resolved in scope.
	pub details: String,
	/// Optional candidate decisions for the Mayor/Lead to choose from.
	#[serde(default)]
	pub options: Option<Vec<String>>,
	/// Emit the signal prefix followed by the JSON `EscalationRecord` instead of prose.
	#[serde(default)]
	pub json_output: Option<bool>,
}

/// Validated escalation payload derived from tool arguments and task-local lineage.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct EscalationCall {
	pub subagent_id: Option<usize>,
	pub convoy_id: Option<String>,
	pub convoy_task_id: Option<String>,
	pub branch: Option<String>,
	pub summary: String,
	pub details: String,
	pub options: Vec<String>,
	pub json_output: bool,
}

/// Native tool registered on research, polecat/engineer, and lead subagent servers.
pub struct EscalateBlocker;

tool_impl! {
	EscalateBlocker {
		name: "escalate_blocker",
		args: EscalateBlockerArgs,
		description: "Escalate a blocking decision to the Mayor/Lead when the task contract conflicts with existing code or exceeds your scope. Records a structured escalation with your current subagent/Convoy/task/branch context and immediately ends this worker turn; do not call other tools afterward.",
		parameters: json!({
					"type": "object",
					"required": ["summary", "details"],
					"properties": {
						"summary": {
							"type": "string",
							"description": "Short decision-oriented statement of the blocker"
						},
						"details": {
							"type": "string",
							"description": "Full context, contradiction, and why in-scope resolution is unsafe"
						},
						"options": {
							"type": "array",
							"items": { "type": "string" },
							"description": "Optional candidate decisions for the Mayor/Lead"
						},
						"json_output": {
							"type": "boolean",
							"description": "Prefix the turn-stop signal to a JSON escalation record (default: false)"
						}
					}
				}),
		call: args => escalate_blocker_exec(args).await,
	}
}

/// Validate/preview an escalation against the caller's task-local [`SwarmTaskContext`].
pub(crate) fn prepare_escalation(
	ctx: &SwarmTaskContext,
	args: EscalateBlockerArgs,
) -> Result<EscalationCall, String> {
	let summary = args.summary.trim().to_string();
	let details = args.details.trim().to_string();
	if summary.is_empty() {
		return Err("`summary` is required to escalate".to_string());
	}
	if details.is_empty() {
		return Err("`details` is required to escalate".to_string());
	}
	let options = args
		.options
		.unwrap_or_default()
		.into_iter()
		.map(|option| option.trim().to_string())
		.filter(|option| !option.is_empty())
		.collect();

	Ok(EscalationCall {
		subagent_id: ctx.task_id,
		convoy_id: ctx.convoy_id.clone(),
		convoy_task_id: ctx.convoy_task_id.clone(),
		branch: ctx.branch.clone(),
		summary,
		details,
		options,
		json_output: args.json_output.unwrap_or(false),
	})
}

/// Render the turn-stopping tool result. The prefix MUST be the very first character so
/// BudgetEnforcementHook recognizes it via `starts_with`.
pub(crate) fn render_escalation(
	record: &EscalationRecord,
	json_output: bool,
) -> Result<String, String> {
	if json_output {
		let payload = serde_json::to_string_pretty(record).map_err(|e| e.to_string())?;
		return Ok(format!("{ESCALATION_SIGNAL_PREFIX} {payload}"));
	}

	let mut out = format!(
		"{ESCALATION_SIGNAL_PREFIX} escalation #{}: {}\n  Details: {}",
		record.id, record.summary, record.details
	);
	if !record.options.is_empty() {
		out.push_str(&format!("\n  Options: {}", record.options.join(" | ")));
	}
	out.push_str(&format!(
		"\n  Context: subagent={} convoy={} task={} branch={}",
		opt_display(record.subagent_id),
		opt_display(record.convoy_id.as_deref()),
		opt_display(record.convoy_task_id.as_deref()),
		opt_display(record.branch.as_deref()),
	));
	Ok(out)
}

fn opt_display<T: std::fmt::Display>(value: Option<T>) -> String {
	value.map_or_else(|| "none".to_string(), |v| v.to_string())
}

/// Execute the escalation with an injectable recorder (used by behavior tests to avoid
/// mutating the global Convoy store).
pub(crate) async fn escalate_blocker_exec_with<F>(
	args: EscalateBlockerArgs,
	record: F,
) -> Result<String, ToolExecutionError>
where
	F: FnOnce(&EscalationCall) -> EscalationRecord,
{
	let ctx = current_task_context().ok_or_else(|| {
		ToolExecutionError::other(
			"escalate_blocker is only available inside a delegated swarm task",
		)
	})?;
	let call = prepare_escalation(&ctx, args).map_err(ToolExecutionError::other)?;
	let escalation = record(&call);
	render_escalation(&escalation, call.json_output).map_err(ToolExecutionError::other)
}

/// Production entry point: persist the escalation, then stop the child turn cleanly.
pub(crate) async fn escalate_blocker_exec(
	args: EscalateBlockerArgs,
) -> Result<String, ToolExecutionError> {
	escalate_blocker_exec_with(args, |call| {
		convoy::record_escalation(EscalationInput {
			subagent_id: call.subagent_id,
			convoy_id: call.convoy_id.clone(),
			convoy_task_id: call.convoy_task_id.clone(),
			branch: call.branch.clone(),
			summary: call.summary.clone(),
			details: call.details.clone(),
			options: call.options.clone(),
		})
	})
	.await
}

#[cfg(test)]
mod tests;
