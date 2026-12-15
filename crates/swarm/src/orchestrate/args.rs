//! Shared argument shape and validation helpers for `swarm_orchestrate`.

use serde::Deserialize;

use super::super::convoy::ConvoyTaskSpec;
use refinery_base::Error;

#[derive(Debug, Deserialize)]
pub struct SwarmOrchestrateArgs {
	/// Operation to perform.
	pub action: String,
	#[serde(default)]
	pub convoy_id: Option<String>,
	/// Supervisor operation for action="scheduler" (default status).
	#[serde(default)]
	pub scheduler_action: Option<String>,
	#[serde(default)]
	pub title: Option<String>,
	#[serde(default)]
	pub goal: Option<String>,
	#[serde(default)]
	pub tasks: Option<Vec<ConvoyTaskSpec>>,
	#[serde(default)]
	pub formula: Option<String>,
	#[serde(default)]
	pub targets: Option<Vec<String>>,
	#[serde(default)]
	pub acceptance_filter: Option<String>,
	/// Dispatch the first ready wave immediately after create/formula (default true).
	#[serde(default)]
	pub dispatch: Option<bool>,
	/// Prune task worktrees after a successful Refinery fast-forward (default true).
	#[serde(default)]
	pub prune: Option<bool>,
	#[serde(default)]
	pub escalation_id: Option<usize>,
	#[serde(default)]
	pub resolution: Option<String>,
	#[serde(default)]
	pub requeue: Option<bool>,
	#[serde(default)]
	pub unresolved_only: Option<bool>,
	#[serde(default)]
	pub force: Option<bool>,
	#[serde(default)]
	pub json_output: Option<bool>,
	/// Compact read/operator output (default true); false restores full detail.
	#[serde(default)]
	pub summary_only: Option<bool>,
	// Optional fields for action="config". Omitted fields retain their current values.
	#[serde(default)]
	pub mode: Option<String>,
	#[serde(default)]
	pub max_depth: Option<usize>,
	#[serde(default)]
	pub auto_worktree: Option<bool>,
	#[serde(default)]
	pub auto_refinery: Option<bool>,
	#[serde(default)]
	pub max_refinery_retries: Option<u32>,
	#[serde(default)]
	pub witness_enabled: Option<bool>,
	#[serde(default)]
	pub local_orchestration: Option<bool>,
	#[serde(default)]
	pub mayor_mcp_allowlist: Option<Vec<String>>,
	#[serde(default)]
	pub worker_mcp_ceiling: Option<Vec<String>>,
}

pub(super) fn required<'a>(value: Option<&'a str>, name: &str) -> Result<&'a str, Error> {
	value
		.map(str::trim)
		.filter(|s| !s.is_empty())
		.ok_or_else(|| format!("`{name}` is required for this action"))
		.map_err(Error::from)
}
