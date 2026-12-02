//! `escalate_blocker` tool: structured worker escalation with a clean turn-stop signal.
//!
//! The tool is intentionally available only to delegated swarm workers. It records the
//! blocker in the shared [`convoy`] escalation registry using the subagent's task-local
//! lineage (task id, Convoy, Convoy task, and Git branch), then returns text beginning
//! with [`ESCALATION_SIGNAL_PREFIX`] so `BudgetEnforcementHook` stops the child turn
//! immediately instead of burning more completion tokens.

use rig::tool::{Tool, ToolContext, ToolExecutionError};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{
	ESCALATION_SIGNAL_PREFIX,
	convoy::{self, EscalationRecord},
};
use crate::loop_v1::tools::workspace::{SwarmTaskContext, current_task_context};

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

impl Tool for EscalateBlocker {
	const NAME: &'static str = "escalate_blocker";
	type Error = ToolExecutionError;
	type Args = EscalateBlockerArgs;
	type Output = String;

	fn description(&self) -> String {
		"Escalate a blocking decision to the Mayor/Lead when the task contract conflicts with existing code or exceeds your scope. Records a structured escalation with your current subagent/Convoy/task/branch context and immediately ends this worker turn; do not call other tools afterward.".to_string()
	}

	fn parameters(&self) -> Value {
		json!({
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
		})
	}

	async fn call(
		&self,
		_ctx: &mut ToolContext,
		args: Self::Args,
	) -> Result<Self::Output, Self::Error> {
		escalate_blocker_exec(args).await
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
/// [`BudgetEnforcementHook`] recognizes it via `starts_with`.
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
		convoy::record_escalation(
			call.subagent_id,
			call.convoy_id.clone(),
			call.convoy_task_id.clone(),
			call.branch.clone(),
			call.summary.clone(),
			call.details.clone(),
			call.options.clone(),
		)
	})
	.await
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::loop_v1::tools::workspace::with_task_workspace;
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
			serde_json::from_value(json!({"summary": "s", "details": "d"}))
				.expect("minimal args");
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
}
