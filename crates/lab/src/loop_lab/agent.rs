//! Internal provider-backed agent bridge. Runs in a fresh fixture-rooted subprocess.

use std::{collections::BTreeSet, time::Duration};

use rig::tool::{Tool, ToolContext};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::model::{AgentTelemetry, CandidateTopology};
use refinery_agent::AgentLoop;
use refinery_base::Error;
use refinery_base::error::Context as _;
use refinery_swarm::{
	delegate::{
		DelegateTask, DelegateTaskArgs, SubagentManifest, SubagentRecord,
		list_subagent_records,
	},
	tool_exposure::TaskToolPolicy,
};

/// Version 3 carries the run's tool switches, so the child installs them before any offer list
/// is built. Version 2 carried the optional convoy topology and the trial's deadline, so a
/// convoy child can stop in time to report instead of being killed mid-convoy with nothing to
/// show.
pub(crate) const LAB_AGENT_REQUEST_VERSION: u32 = 3;
const MAX_PROMPT_CHARS: usize = 32_768;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AgentRequest {
	pub schema_version: u32,
	pub prompt: String,
	pub model: String,
	pub max_turns: usize,
	pub max_tokens: Option<u64>,
	pub max_cost_usd: f64,
	pub allowed_paths: Vec<String>,
	/// How long the whole trial may take, in seconds; `0` asks for no child-side deadline and
	/// leaves the stopping to the parent's process-group kill.
	#[serde(default)]
	pub timeout_secs: u64,
	/// Present, the child creates and runs a convoy in the fixture workspace instead of one
	/// delegate worker.
	#[serde(default)]
	pub topology: Option<CandidateTopology>,
	/// Tools every offer list of this run goes without. One of this and `keep_only`, never
	/// both.
	#[serde(default)]
	pub leave_out: Option<Vec<String>>,
	/// The only tools any offer list of this run keeps.
	#[serde(default)]
	pub keep_only: Option<Vec<String>>,
}

impl AgentRequest {
	pub fn validate(&self) -> Result<(), Error> {
		if self.schema_version != LAB_AGENT_REQUEST_VERSION {
			return Err(format!(
				"unsupported lab agent request version {}",
				self.schema_version
			)
			.into());
		}
		if self.prompt.trim().is_empty() || self.prompt.chars().count() > MAX_PROMPT_CHARS {
			return Err(
				format!("lab agent prompt must contain 1..={MAX_PROMPT_CHARS} chars").into(),
			);
		}
		if !(1..=200).contains(&self.max_turns) {
			return Err("lab agent max_turns must be in 1..=200".into());
		}
		if !self.max_cost_usd.is_finite() || self.max_cost_usd <= 0.0 {
			return Err("lab agent max_cost_usd must be finite and positive".into());
		}
		if self.allowed_paths.is_empty() || self.allowed_paths.len() > 32 {
			return Err("lab agent requires 1..=32 allowed paths".into());
		}
		if let Some(topology) = &self.topology {
			let mut topology = topology.clone();
			topology.validate()?;
		}
		refinery_toolpack::switches::ToolSwitches::new(
			self.leave_out.as_deref(),
			self.keep_only.as_deref(),
		)?;
		Ok(())
	}
}

/// Install the request's tool switches in this process. The lab-agent child calls this once,
/// right after the request is read, so every offer list it goes on to build — the root's, a
/// hosted worker's, the model on this machine's — is already subtracted. A request that names
/// an unknown tool is an error here, before anything is offered.
pub(crate) fn install_request_switches(request: &AgentRequest) -> Result<(), Error> {
	let switches = refinery_toolpack::switches::ToolSwitches::new(
		request.leave_out.as_deref(),
		request.keep_only.as_deref(),
	)?;
	refinery_toolpack::switches::set(Some(switches));
	Ok(())
}

/// Execute one bounded worker in the current fixture process. Credentials are discovered from
/// ancestor `.env.toml` files and are never included in the request or response. A request with
/// a topology runs a convoy instead; everything else is today's single delegate worker.
pub(crate) async fn execute_agent_request(request: AgentRequest) -> AgentTelemetry {
	if let Err(error) = request.validate() {
		return failed_telemetry(&request, error.to_string());
	}
	if let Err(error) = install_request_switches(&request) {
		return failed_telemetry(&request, error.to_string());
	}
	if let Err(error) = AgentLoop::initialize_from_workspace() {
		return failed_telemetry(&request, error.to_string());
	}
	if request.topology.is_some() {
		return convoy::execute_convoy_request(request).await;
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
	// A rejected worker still spent turns, tokens and money. The delegate tool turns a failed
	// outcome into a bare error, so note which records existed before the call and recover the
	// one this call created, rather than reporting a run that looks as if it never happened.
	let known_ids: BTreeSet<usize> =
		list_subagent_records().into_iter().map(|r| r.id).collect();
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
		Err(error) => match newest_unseen_record(list_subagent_records(), &known_ids) {
			Some(record) => telemetry_from_record(&request, &record, error.to_string()),
			None => failed_telemetry(&request, error.to_string()),
		},
	}
}

/// The record a call created, ignoring everything already registered. A lab agent runs exactly
/// one worker, so the newest unseen record is that worker.
fn newest_unseen_record(
	records: Vec<SubagentRecord>,
	known_ids: &BTreeSet<usize>,
) -> Option<SubagentRecord> {
	records
		.into_iter()
		.filter(|record| !known_ids.contains(&record.id))
		.max_by_key(|record| record.id)
}

/// Telemetry for a worker whose outcome the tool rejected: the record's own numbers, reported
/// under the error the call returned.
fn telemetry_from_record(
	request: &AgentRequest,
	record: &SubagentRecord,
	error: String,
) -> AgentTelemetry {
	let manifest = serde_json::to_value(SubagentManifest::from_record(record))
		.unwrap_or_else(|_| Value::Object(serde_json::Map::new()));
	let mut telemetry = telemetry_from_manifest(request, &manifest);
	telemetry.error = Some(error.chars().take(400).collect());
	telemetry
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

pub(crate) fn run_lab_agent(request: AgentRequest) -> Result<AgentTelemetry, Error> {
	let runtime = tokio::runtime::Builder::new_multi_thread()
		.enable_all()
		.worker_threads(2)
		.build()
		.context("lab agent runtime")?;
	let telemetry = runtime.block_on(execute_agent_request(request));
	let _ = runtime.block_on(refinery_swarm::delegate::shutdown_subagents(
		Duration::from_secs(5),
	));
	Ok(telemetry)
}

mod convoy;

#[cfg(test)]
mod tests;
