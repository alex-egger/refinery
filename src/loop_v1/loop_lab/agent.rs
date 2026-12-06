//! Internal provider-backed agent bridge. Runs in a fresh fixture-rooted subprocess.

use std::time::Duration;

use rig::tool::{Tool, ToolContext};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::model::AgentTelemetry;
use crate::loop_v1::{
	agent::AgentLoop,
	swarm::delegate::{DelegateTask, DelegateTaskArgs},
	swarm::tool_exposure::TaskToolPolicy,
};

pub(crate) const LAB_AGENT_REQUEST_VERSION: u32 = 1;
const MAX_PROMPT_CHARS: usize = 32_768;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AgentRequest {
	pub schema_version: u32,
	pub prompt: String,
	pub model: String,
	pub max_turns: usize,
	pub max_tokens: Option<u64>,
	pub max_cost_usd: f64,
	pub allowed_paths: Vec<String>,
}

impl AgentRequest {
	pub fn validate(&self) -> Result<(), String> {
		if self.schema_version != LAB_AGENT_REQUEST_VERSION {
			return Err(format!(
				"unsupported lab agent request version {}",
				self.schema_version
			));
		}
		if self.prompt.trim().is_empty() || self.prompt.chars().count() > MAX_PROMPT_CHARS {
			return Err(format!(
				"lab agent prompt must contain 1..={MAX_PROMPT_CHARS} chars"
			));
		}
		if !(1..=200).contains(&self.max_turns) {
			return Err("lab agent max_turns must be in 1..=200".to_string());
		}
		if !self.max_cost_usd.is_finite() || self.max_cost_usd <= 0.0 {
			return Err("lab agent max_cost_usd must be finite and positive".to_string());
		}
		if self.allowed_paths.is_empty() || self.allowed_paths.len() > 32 {
			return Err("lab agent requires 1..=32 allowed paths".to_string());
		}
		Ok(())
	}
}

/// Execute one bounded worker in the current fixture process. Credentials are discovered from
/// ancestor `.env.toml` files and are never included in the request or response.
pub(crate) async fn execute_agent_request(request: AgentRequest) -> AgentTelemetry {
	if let Err(error) = request.validate() {
		return failed_telemetry(&request, error);
	}
	if let Err(error) = AgentLoop::initialize_from_workspace() {
		return failed_telemetry(&request, error.to_string());
	}
	let args = DelegateTaskArgs {
		task: Some(request.prompt.clone()),
		role: Some("engineer".to_string()),
		model: Some(request.model.clone()),
		max_turns: Some(request.max_turns),
		max_tokens: request.max_tokens,
		max_cost_usd: Some(request.max_cost_usd),
		worktree: Some(false),
		owns: Some(request.allowed_paths.clone()),
		reads: Some(Vec::new()),
		background: Some(false),
		json_output: Some(true),
		summary_only: Some(true),
		tool_policy: Some(TaskToolPolicy {
			native_tools: None,
			mcp_tools: Some(Vec::new()),
		}),
		..DelegateTaskArgs::default()
	};
	match DelegateTask.call(&mut ToolContext::new(), args).await {
		Ok(raw) => {
			// DelegateTool.call returns the raw JSON String; parse it directly.
			match serde_json::from_str::<Value>(&raw) {
				Ok(manifest) => telemetry_from_manifest(&request, &manifest),
				Err(error) => {
					failed_telemetry(&request, format!("delegate JSON manifest: {error}"))
				}
			}
		}
		Err(error) => failed_telemetry(&request, error.to_string()),
	}
}

pub(crate) fn failed_telemetry(request: &AgentRequest, error: String) -> AgentTelemetry {
	AgentTelemetry {
		status: "failed".to_string(),
		model: request.model.clone(),
		output: String::new(),
		error: Some(error.chars().take(400).collect()),
		elapsed_ms: 0,
		turns_used: 0,
		max_turns: request.max_turns,
		tokens_used: 0,
		prompt_tokens: None,
		completion_tokens: None,
		cached_tokens: 0,
		cost_usd: 0.0,
		cost_reported: false,
		retries: 0,
		budget_exhausted: None,
		structured_status: None,
		stop_reason: Some("error".to_string()),
	}
}

fn telemetry_from_manifest(request: &AgentRequest, manifest: &Value) -> AgentTelemetry {
	AgentTelemetry {
		status: text(manifest, "status").unwrap_or_else(|| "failed".to_string()),
		model: text(manifest, "model").unwrap_or_else(|| request.model.clone()),
		output: text(manifest, "summary")
			.or_else(|| {
				manifest
					.pointer("/structured/summary")
					.and_then(Value::as_str)
					.map(str::to_string)
			})
			.unwrap_or_default(),
		error: text(manifest, "error"),
		elapsed_ms: integer(manifest, "elapsed_ms").unwrap_or(0),
		turns_used: integer(manifest, "turns_used").unwrap_or(0) as usize,
		max_turns: integer(manifest, "max_turns").unwrap_or(request.max_turns as u64) as usize,
		tokens_used: integer(manifest, "tokens_used").unwrap_or(0),
		prompt_tokens: integer(manifest, "prompt_tokens"),
		completion_tokens: integer(manifest, "completion_tokens"),
		cached_tokens: integer(manifest, "cached_tokens").unwrap_or(0),
		cost_usd: manifest
			.get("cost_usd")
			.and_then(Value::as_f64)
			.unwrap_or(0.0),
		cost_reported: manifest
			.get("cost_reported")
			.and_then(Value::as_bool)
			.unwrap_or(false),
		retries: integer(manifest, "retries").unwrap_or(0) as u32,
		budget_exhausted: text(manifest, "budget_exhausted"),
		structured_status: terminal_status(manifest),
		stop_reason: text(manifest, "stop_reason"),
	}
}

fn terminal_status(manifest: &Value) -> Option<String> {
	if manifest
		.pointer("/structured/status")
		.and_then(Value::as_str)
		== Some("blocked")
	{
		return Some("blocked".to_string());
	}
	match text(manifest, "status").as_deref() {
		Some("completed") => Some("complete".to_string()),
		Some(status) => Some(status.to_string()),
		None => None,
	}
}

fn text(value: &Value, key: &str) -> Option<String> {
	value
		.get(key)
		.and_then(Value::as_str)
		.map(|text| text.chars().take(400).collect())
}

fn integer(value: &Value, key: &str) -> Option<u64> {
	value.get(key).and_then(Value::as_u64)
}

pub(crate) fn run_lab_agent(request: AgentRequest) -> Result<AgentTelemetry, String> {
	let runtime = tokio::runtime::Builder::new_multi_thread()
		.enable_all()
		.worker_threads(2)
		.build()
		.map_err(|error| format!("lab agent runtime: {error}"))?;
	let telemetry = runtime.block_on(execute_agent_request(request));
	let _ = runtime.block_on(crate::loop_v1::swarm::delegate::shutdown_subagents(
		Duration::from_secs(5),
	));
	Ok(telemetry)
}

#[cfg(test)]
mod tests {
	use serde_json::json;

	use super::*;

	fn request() -> AgentRequest {
		AgentRequest {
			schema_version: 1,
			prompt: "fix the fixture".to_string(),
			model: "cheap".to_string(),
			max_turns: 12,
			max_tokens: Some(1000),
			max_cost_usd: 0.1,
			allowed_paths: vec!["src/lib.rs".to_string()],
		}
	}

	#[test]
	fn maps_manifest_without_treating_missing_cost_as_reported() {
		let manifest = json!({
			"status": "completed", "model": "tencent/hy4-flash", "summary": "fixed",
			"elapsed_ms": 42, "turns_used": 2, "max_turns": 12,
			"tokens_used": 100, "prompt_tokens": 80, "completion_tokens": 20,
			"cost_usd": 0.0, "cost_reported": false, "retries": 1,
			"structured": {"status": "blocked", "summary": "could not verify"},
			"stop_reason": "completed"
		});
		let telemetry = telemetry_from_manifest(&request(), &manifest);
		assert_eq!(telemetry.structured_status.as_deref(), Some("blocked"));
		assert!(!telemetry.cost_reported);
		assert_eq!(telemetry.cost_usd, 0.0);
		assert_eq!(telemetry.retries, 1);
	}

	#[test]
	fn maps_completed_lifecycle_to_structured_complete() {
		let manifest = json!({
			"schema_version": 1,
			"status": "completed",
			"summary": "done",
			"structured": {"status": "complete"},
			"telemetry": {"turns_used": 2, "max_turns": 8, "elapsed_ms": 3}
		});
		let telemetry = telemetry_from_manifest(&request(), &manifest);
		assert!(telemetry.completed());
		assert_eq!(telemetry.structured_status.as_deref(), Some("complete"));
	}

	#[test]
	fn rejects_invalid_request_before_provider_initialization() {
		let mut invalid = request();
		invalid.max_turns = 0;
		let runtime = tokio::runtime::Builder::new_current_thread()
			.enable_all()
			.build()
			.unwrap();
		let telemetry = runtime.block_on(execute_agent_request(invalid));
		assert_eq!(telemetry.status, "failed");
		assert!(telemetry.error.unwrap().contains("max_turns"));
	}
}
