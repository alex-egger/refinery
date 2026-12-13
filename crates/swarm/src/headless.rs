//! What a short-lived process may ask of the swarm: the actions that need no live runtime are
//! answered from the durable state alone, and the rest are refused by name, as JSON a caller can
//! read. The `refinery swarm` command and ProofPatch's command both stand on it.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{formulas::BUILTIN_FORMULAS, orchestrate::execute_swarm_action_json};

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

/// A short-lived process reads durable tasks and the durable pause flag, but it is not
/// attached to another process's supervisor and cannot advance one.
fn offline_scheduler_status(mut value: Value) -> Value {
	if !value.is_object() {
		return value;
	}
	value["scope"] = json!("offline-durable");
	value["process_local_state_observed"] = json!(false);
	value["note"] = json!(
		"Headless status reads durable Convoy/task state, including the durable pause flag. It does not observe another process's in-flight supervisor; use the interactive runtime or `refinery swarm --run` to advance a Convoy."
	);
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
	pub fn execute_json(
		payload: Value,
	) -> refinery_base::BoxedFuture<'static, Result<Value, SwarmControlError>> {
		std::boxed::Box::pin(Self::execute_json_chain(payload))
	}

	async fn execute_json_chain(payload: Value) -> Result<Value, SwarmControlError> {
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
				error: err.to_string(),
				action: Some(action),
				requires_live_runtime: None,
			}),
		}
	}
}

#[cfg(test)]
mod tests;
