//! Headless JSON control facade for swarm orchestration.
//!
//! Exposes a short-lived CLI interface for inspecting and mutating durable
//! Convoy state without running the interactive TUI or a background worker host.

use std::{io::Read, process::ExitCode};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::loop_v1::{
	AgentLoop,
	swarm::{formulas::BUILTIN_FORMULAS, orchestrate::execute_swarm_action_json},
};

/// Structured error produced by [`SwarmControl`].
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SwarmControlError {
	/// Human-readable description of the error or rejection.
	pub error: String,
	/// Action name if known.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub action: Option<String>,
	/// Flag indicating whether the action requires the live interactive/headless host.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub requires_live_runtime: Option<bool>,
}

impl std::fmt::Display for SwarmControlError {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		write!(f, "{}", self.error)
	}
}

impl std::error::Error for SwarmControlError {}

fn parse_headless_scheduler_action(payload: &Value) -> Result<String, SwarmControlError> {
	let invalid = |detail: String| SwarmControlError {
		error: detail,
		action: Some("scheduler".to_string()),
		requires_live_runtime: None,
	};
	match payload.get("scheduler_action") {
		None | Some(Value::Null) => Ok("status".to_string()),
		Some(Value::String(operation)) => {
			let operation = operation.trim().to_ascii_lowercase();
			if matches!(operation.as_str(), "status" | "pause" | "resume" | "start") {
				Ok(operation)
			} else {
				Err(invalid(format!(
					"unknown scheduler_action `{operation}`; expected status, pause, resume, or start"
				)))
			}
		}
		Some(_) => Err(invalid(
			"scheduler_action must be a string: status, pause, resume, or start".to_string(),
		)),
	}
}

/// A short-lived process can read durable tasks, but it cannot observe another process's supervisor.
fn offline_scheduler_status(mut value: Value) -> Value {
	if !value.is_object() {
		return value;
	}
	value["scope"] = json!("offline-durable");
	value["process_local_state_observed"] = json!(false);
	value["note"] = json!(
		"Headless status reads durable Convoy/task state only. Live process-local supervisor pause state is not observed; use the interactive runtime for pause/resume/start."
	);
	if let Some(convoys) = value["convoys"].as_array_mut() {
		for convoy in convoys {
			if convoy.is_object() {
				convoy["state"] = json!("unknown");
			}
		}
	}
	value
}

fn short_lived_action_allowed(action: &str) -> bool {
	matches!(
		action,
		"list"
			| "show"
			| "status"
			| "health"
			| "escalations"
			| "worktrees"
			| "config"
			| "scheduler"
			| "formulas"
			| "create"
			| "formula"
	)
}

/// Headless control interface for swarm orchestration.
pub struct SwarmControl;

impl SwarmControl {
	/// Execute a JSON payload against the swarm orchestrator with short-lived process constraints.
	///
	/// Rejects long-lived operations requiring background worker runtimes (`dispatch`, `refinery`,
	/// `resolve`, `create`/`formula` with dispatch) and executes safe inspection/state controls.
	pub async fn execute_json(payload: Value) -> Result<Value, SwarmControlError> {
		let action = match payload.get("action").and_then(Value::as_str) {
			Some(a) => a.trim().to_ascii_lowercase(),
			None => {
				return Err(SwarmControlError {
					error: "missing or invalid `action` field in payload".to_string(),
					action: None,
					requires_live_runtime: None,
				});
			}
		};

		let scheduler_action = if action == "scheduler" {
			Some(parse_headless_scheduler_action(&payload)?)
		} else {
			None
		};
		if scheduler_action
			.as_deref()
			.is_some_and(|operation| operation != "status")
		{
			let operation = scheduler_action.unwrap_or_default();
			return Err(SwarmControlError {
				error: format!(
					"action `scheduler` with scheduler_action `{operation}` requires a live runtime; process-local supervisor controls are unavailable in a short-lived headless process"
				),
				action: Some("scheduler".to_string()),
				requires_live_runtime: Some(true),
			});
		}

		// Explicitly reject actions requiring a live runtime.
		match action.as_str() {
			"dispatch" => {
				return Err(SwarmControlError {
					error: "action `dispatch` requires a live runtime (interactive or long-lived host); background workers do not survive short-lived process exit".to_string(),
					action: Some("dispatch".to_string()),
					requires_live_runtime: Some(true),
				});
			}
			"refinery" => {
				return Err(SwarmControlError {
					error: "action `refinery` requires a live runtime (interactive or long-lived host); background workers do not survive short-lived process exit".to_string(),
					action: Some("refinery".to_string()),
					requires_live_runtime: Some(true),
				});
			}
			"resolve" | "resolve_escalation" | "resolve-escalation" => {
				return Err(SwarmControlError {
					error: "action `resolve_escalation` requires a live runtime (interactive or long-lived host) to resume and dispatch tasks".to_string(),
					action: Some(action),
					requires_live_runtime: Some(true),
				});
			}
			"create" | "formula" => {
				let dispatch_requested = payload
					.get("dispatch")
					.and_then(Value::as_bool)
					.unwrap_or(true);
				if dispatch_requested {
					return Err(SwarmControlError {
						error: format!(
							"action `{action}` with dispatch=true requires a live runtime; specify `dispatch: false` for offline convoy creation or use the interactive host"
						),
						action: Some(action),
						requires_live_runtime: Some(true),
					});
				}
			}
			_ => {}
		}

		// Safe allowlist of operations meaningful in a short-lived process.
		if !short_lived_action_allowed(&action) {
			return Err(SwarmControlError {
				error: format!("unsupported or unknown swarm action `{action}`"),
				action: Some(action),
				requires_live_runtime: None,
			});
		}

		// Handle formulas listing directly for JSON shape guarantee
		if action == "formulas" {
			let list: Vec<Value> = BUILTIN_FORMULAS
				.iter()
				.map(|f| json!({ "name": f.name, "summary": f.summary }))
				.collect();
			return Ok(Value::Array(list));
		}

		let mut payload = payload;
		// Force json_output to guarantee structured output. Scheduler remains a real scheduler
		// action; it is not an alias for global config.
		payload["json_output"] = Value::Bool(true);

		match execute_swarm_action_json(payload).await {
			Ok(json_str) => match serde_json::from_str::<Value>(&json_str) {
				Ok(val) => Ok(if action == "scheduler" {
					offline_scheduler_status(val)
				} else {
					val
				}),
				Err(_) => Ok(Value::String(json_str)),
			},
			Err(err) => Err(SwarmControlError {
				error: err,
				action: Some(action),
				requires_live_runtime: None,
			}),
		}
	}

	/// Render any serializable value as pretty-printed JSON.
	pub fn render_pretty_json<T: Serialize>(value: &T) -> Result<String, String> {
		serde_json::to_string_pretty(value)
			.map_err(|e| format!("JSON serialization error: {e}"))
	}
}

/// Read and validate JSON payload text from an input reader (such as stdin).
pub fn parse_cli_payload_from_reader(reader: &mut impl Read) -> Result<String, String> {
	let mut buf = String::new();
	reader
		.read_to_string(&mut buf)
		.map_err(|e| format!("failed to read from stdin: {e}"))?;
	let trimmed = buf.trim();
	if trimmed.is_empty() {
		return Err("empty JSON payload from stdin".to_string());
	}
	Ok(trimmed.to_string())
}

/// Parse CLI arguments into a raw JSON string.
///
/// Accepts `['<json-object>']` or `['-']` (reading from stdin).
pub fn parse_cli_payload(args: &[String]) -> Result<String, String> {
	if args.is_empty() {
		return Err(
			"missing payload argument for `swarm` command; pass '<json-object>' or '-' to read from stdin"
				.to_string(),
		);
	}
	if args.len() > 1 {
		return Err("unexpected extra arguments for `swarm` command".to_string());
	}
	let arg = &args[0];
	if arg == "-" {
		parse_cli_payload_from_reader(&mut std::io::stdin())
	} else {
		let trimmed = arg.trim();
		if trimmed.is_empty() {
			return Err("empty JSON payload argument".to_string());
		}
		Ok(trimmed.to_string())
	}
}

/// Helper for executing a headless payload string and returning (stdout_json, is_success).
pub async fn execute_headless_str(raw: &str) -> (String, bool) {
	let value: Value = match serde_json::from_str(raw) {
		Ok(v) => v,
		Err(err) => {
			let err_val = json!({
				"error": format!("invalid JSON payload: {err}")
			});
			return (serde_json::to_string_pretty(&err_val).unwrap(), false);
		}
	};

	if !value.is_object() {
		let err_val = json!({
			"error": "JSON payload must be an object"
		});
		return (serde_json::to_string_pretty(&err_val).unwrap(), false);
	}

	match SwarmControl::execute_json(value).await {
		Ok(result) => (serde_json::to_string_pretty(&result).unwrap(), true),
		Err(err) => (serde_json::to_string_pretty(&err).unwrap(), false),
	}
}

/// Execute the headless swarm CLI command, printing exactly one machine-readable JSON value
/// to stdout and routing diagnostics to stderr.
pub fn run_swarm_cli(args: &[String]) -> ExitCode {
	let rt = match tokio::runtime::Builder::new_current_thread()
		.enable_all()
		.build()
	{
		Ok(rt) => rt,
		Err(err) => {
			eprintln!("error: failed to initialize tokio runtime: {err}");
			let err_val = json!({
				"error": format!("failed to initialize tokio runtime: {err}")
			});
			println!("{}", serde_json::to_string_pretty(&err_val).unwrap());
			return ExitCode::FAILURE;
		}
	};
	rt.block_on(run_swarm_cli_async(args))
}

pub async fn run_swarm_cli_async(args: &[String]) -> ExitCode {
	if args
		.first()
		.is_some_and(|arg| arg == "--help" || arg == "-h")
	{
		let help = json!({
			"usage": "loop-engineering swarm '<json-object>' | loop-engineering swarm -",
			"description": "Headless JSON control facade for swarm orchestration",
			"supported_actions": [
				"list",
				"show",
				"status",
				"health",
				"escalations",
				"worktrees",
				"config",
				"scheduler (status only)",
				"formulas",
				"create (dispatch=false)",
				"formula (dispatch=false)"
			],
			"rejected_actions": [
				"dispatch",
				"refinery",
				"resolve",
				"resolve_escalation",
				"scheduler pause/resume/start"
			],
			"lifecycle_limits": "Background workers and process-local supervisor controls require the long-lived host; headless scheduler status reads durable tasks but does not observe live pause state"
		});
		eprintln!("Usage: loop-engineering swarm '<json-object>' | loop-engineering swarm -");
		println!("{}", serde_json::to_string_pretty(&help).unwrap());
		return ExitCode::SUCCESS;
	}

	let raw = match parse_cli_payload(args) {
		Ok(raw) => raw,
		Err(err) => {
			eprintln!("error: {err}");
			let err_val = json!({ "error": err });
			println!("{}", serde_json::to_string_pretty(&err_val).unwrap());
			return ExitCode::FAILURE;
		}
	};

	let value: Value = match serde_json::from_str(&raw) {
		Ok(v) => v,
		Err(err) => {
			eprintln!("error: invalid JSON payload: {err}");
			let err_val = json!({
				"error": format!("invalid JSON payload: {err}")
			});
			println!("{}", serde_json::to_string_pretty(&err_val).unwrap());
			return ExitCode::FAILURE;
		}
	};

	if !value.is_object() {
		eprintln!("error: JSON payload must be an object");
		let err_val = json!({
			"error": "JSON payload must be an object"
		});
		println!("{}", serde_json::to_string_pretty(&err_val).unwrap());
		return ExitCode::FAILURE;
	}

	if let Err(err) = AgentLoop::initialize_from_workspace() {
		eprintln!("diagnostics: persistence initialization error: {err}");
		let err_val = json!({
			"error": format!("convoy persistence initialization failed: {err}")
		});
		println!("{}", serde_json::to_string_pretty(&err_val).unwrap());
		return ExitCode::FAILURE;
	}

	match SwarmControl::execute_json(value).await {
		Ok(result) => {
			println!("{}", serde_json::to_string_pretty(&result).unwrap());
			ExitCode::SUCCESS
		}
		Err(err) => {
			eprintln!("diagnostics: action rejected or failed: {}", err.error);
			println!("{}", serde_json::to_string_pretty(&err).unwrap());
			ExitCode::FAILURE
		}
	}
}

#[cfg(test)]
mod build_provenance_tests {
	#[test]
	fn status_is_allowed_for_short_lived_read_only_control() {
		assert!(super::short_lived_action_allowed("status"));
		assert!(!super::short_lived_action_allowed("dispatch"));
		assert!(!super::short_lived_action_allowed("unknown"));
	}
}

#[cfg(test)]
mod tests;
