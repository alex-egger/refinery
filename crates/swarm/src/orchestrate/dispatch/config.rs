//! The global swarm config: applying the requested overrides, and rendering the result.

use refinery_base::Error;
use refinery_base::{OrchestratorMode, swarm_config_snapshot, update_swarm_config};

use super::super::args::SwarmOrchestrateArgs;
use super::wants_compact;

/// The compact JSON view, for callers that do not need every config field.
#[derive(serde::Serialize)]
struct CompactConfigView {
	mode: &'static str,
	max_depth: usize,
	auto_worktree: bool,
	auto_refinery: bool,
	max_refinery_retries: u32,
	witness_enabled: bool,
	local_orchestration: bool,
}

/// Apply whatever overrides the args carry, then render the resulting config as JSON.
pub(super) fn apply(args: &SwarmOrchestrateArgs) -> Result<String, Error> {
	let requested_mode = args
		.mode
		.as_deref()
		.map(|raw| {
			OrchestratorMode::parse(raw)
				.ok_or_else(|| format!("unknown orchestrator mode `{raw}`"))
		})
		.transpose()?;
	// The composed prompt follows the mode, so a change asks the session loop to build the
	// agent again once no turn borrows it: the Mayor contract arrives (or leaves) there.
	let previous_mode = swarm_config_snapshot().mode;
	let config = update_swarm_config(|config| {
		if let Some(mode) = requested_mode {
			config.mode = mode;
		}
		if let Some(value) = args.max_depth {
			config.max_depth = value;
		}
		if let Some(value) = args.auto_worktree {
			config.auto_worktree = value;
		}
		if let Some(value) = args.auto_refinery {
			config.auto_refinery = value;
		}
		if let Some(value) = args.max_refinery_retries {
			config.max_refinery_retries = value;
		}
		if let Some(value) = args.witness_enabled {
			config.witness_enabled = value;
		}
		if let Some(value) = args.local_orchestration {
			config.local_orchestration = value;
		}
		if let Some(value) = &args.mayor_mcp_allowlist {
			config.mayor_mcp_allowlist = value.clone();
		}
		if let Some(value) = &args.worker_mcp_ceiling {
			config.worker_mcp_ceiling = value.clone();
		}
	});
	if config.mode != previous_mode {
		crate::request_agent_rebuild();
	}
	if !wants_compact(args) {
		return serde_json::to_string_pretty(&config)
			.map_err(|e| e.to_string())
			.map_err(Error::from);
	}
	let view = CompactConfigView {
		mode: config.mode.as_str(),
		max_depth: config.max_depth,
		auto_worktree: config.auto_worktree,
		auto_refinery: config.auto_refinery,
		max_refinery_retries: config.max_refinery_retries,
		witness_enabled: config.witness_enabled,
		local_orchestration: config.local_orchestration,
	};
	serde_json::to_string_pretty(&view)
		.map_err(|e| e.to_string())
		.map_err(Error::from)
}
