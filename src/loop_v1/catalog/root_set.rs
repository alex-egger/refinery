//! Which tools a session is offered: the Standard and Mayor ceilings, the git-required
//! and schema-cost bookkeeping, and the root allowlists built from them.

use std::collections::BTreeSet;

use super::{ROOT_NATIVE_TOOL_NAMES, native_tool_schema_bytes, profiles};
use crate::loop_v1::{
	mcp::{catalog_mcp_schema_metrics, root_exposed_mcp_tool_names, select_mcp_tool_names},
	model::ModelSpec,
	swarm::{OrchestratorMode, SwarmConfig},
};

/// Focused Standard-mode ceiling before applying the model-specific intersection.
const ROOT_STANDARD_TOOL_NAMES: &[&str] = &[
	"read_directory",
	"read_file",
	"file_outline",
	"code_context",
	"grep",
	"inspect_crate",
	"write_file",
	"patch_lines",
	"refactor_rename",
	"ast_query",
	"checkpoint_workspace",
	"find_symbol",
	"delegate_task",
	"swarm_orchestrate",
	"cargo_verify",
	"workspace_diff",
	"commit_host_patch",
	"web_fetch",
	"docs_search",
	"csv_profile",
	"dns_lookup",
	"tls_cert",
	"http_headers",
	"skill",
	"recall",
	"remember",
	"source_search",
	"source_open",
	"ach",
	"decide",
	"watch",
	"pdf_read",
	"pdf_write",
	"shell",
	"image_gen",
	"image_read",
];

/// How many of `names` are native tools. The rest came from MCP servers.
pub(crate) fn native_count(names: &[String]) -> usize {
	names
		.iter()
		.filter(|name| ROOT_NATIVE_TOOL_NAMES.contains(&name.as_str()))
		.count()
}

/// Tools that need a git repository: a worker's worktree, a convoy, a landing. Outside one they
/// are not offered at all.
pub(crate) const GIT_REQUIRED_TOOL_NAMES: &[&str] =
	&["delegate_task", "swarm_orchestrate", "commit_host_patch"];

/// Exact native allowlist enforced on every completion turn when `OrchestratorMode::Mayor` is active.
pub(crate) const MAYOR_NATIVE_TOOL_NAMES: &[&str] = &[
	"read_directory",
	"read_file",
	"file_outline",
	"grep",
	"find_symbol",
	"ast_query",
	"inspect_crate",
	"workspace_diff",
	"checkpoint_workspace",
	"delegate_task",
	"swarm_orchestrate",
	"escalate_blocker",
	"web_fetch",
	"docs_search",
	"csv_profile",
	"dns_lookup",
	"tls_cert",
	"http_headers",
	"skill",
	"recall",
	"remember",
	"pdf_read",
];

/// Breakdown of wire schema sizes and estimated tokens for active tools.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ToolSchemaCostEstimate {
	pub native_active_count: usize,
	pub native_schema_bytes: usize,
	pub native_schema_tokens: usize,
	pub mcp_active_count: usize,
	pub mcp_withheld_count: usize,
	pub mcp_schema_bytes: usize,
	pub mcp_schema_tokens: usize,
	pub total_active_count: usize,
	pub total_schema_bytes: usize,
	pub total_schema_tokens: usize,
}

/// Compute schema bytes and estimated tokens across native and catalog tools.
pub(crate) fn estimate_active_tools_schema_cost(
	active_tools: &[String],
) -> ToolSchemaCostEstimate {
	let active_set: BTreeSet<&str> = active_tools.iter().map(String::as_str).collect();
	let mut native_active_count = 0;
	let mut native_schema_bytes = 0;

	for tool_name in active_tools {
		if let Some(bytes) = native_tool_schema_bytes(tool_name) {
			native_active_count += 1;
			native_schema_bytes += bytes;
		}
	}

	let mcp_metrics = catalog_mcp_schema_metrics();
	let mut mcp_active_count = 0;
	let mut mcp_withheld_count = 0;
	let mut mcp_schema_bytes = 0;

	for (tool_name, bytes) in &mcp_metrics {
		if active_set.contains(tool_name.as_str()) {
			mcp_active_count += 1;
			mcp_schema_bytes += *bytes;
		} else {
			mcp_withheld_count += 1;
		}
	}

	let native_schema_tokens = native_schema_bytes / 4;
	let mcp_schema_tokens = mcp_schema_bytes / 4;
	let total_active_count = native_active_count + mcp_active_count;
	let total_schema_bytes = native_schema_bytes + mcp_schema_bytes;
	let total_schema_tokens = native_schema_tokens + mcp_schema_tokens;

	ToolSchemaCostEstimate {
		native_active_count,
		native_schema_bytes,
		native_schema_tokens,
		mcp_active_count,
		mcp_withheld_count,
		mcp_schema_bytes,
		mcp_schema_tokens,
		total_active_count,
		total_schema_bytes,
		total_schema_tokens,
	}
}

/// Effective root tool catalog: native tools plus the root MCP exposure allowlist.
#[cfg(test)]
pub(crate) fn root_allowed_tool_names(
	mode: OrchestratorMode,
	swarm: &SwarmConfig,
	root_mcp: &[String],
) -> Vec<String> {
	root_allowed_tool_names_for_model(mode, swarm, root_mcp, &ModelSpec::Kimi)
}

pub(crate) fn root_allowed_tool_names_for_model(
	mode: OrchestratorMode,
	swarm: &SwarmConfig,
	root_mcp: &[String],
	model: &ModelSpec,
) -> Vec<String> {
	let git = crate::loop_v1::swarm::worktree::workspace_is_git_repo();
	let images = crate::loop_v1::image::available();
	root_tools(mode, swarm, root_mcp, model, git, images)
}

/// The same, with both questions answered: whether the workspace is a git repository decides
/// if the tools that need one are on the list, and whether anything here can draw an image
/// decides if `image_gen` is.
pub(crate) fn root_tools(
	mode: OrchestratorMode,
	swarm: &SwarmConfig,
	root_mcp: &[String],
	model: &ModelSpec,
	git: bool,
	images: bool,
) -> Vec<String> {
	let model_ceiling = profiles::model_tool_ceiling(model);
	let mut tools = Vec::new();
	match mode {
		OrchestratorMode::Standard => {
			tools.extend(
				ROOT_STANDARD_TOOL_NAMES
					.iter()
					.filter(|name| model_ceiling.contains(name))
					.map(|name| (*name).to_string()),
			);
			for name in root_exposed_mcp_tool_names(root_mcp) {
				if !tools.contains(&name) {
					tools.push(name);
				}
			}
		}
		OrchestratorMode::Mayor => {
			let selected_mcp = select_mcp_tool_names(root_mcp);
			for name in crate::loop_v1::swarm::mayor_allowed_tool_names(swarm) {
				let native = MAYOR_NATIVE_TOOL_NAMES.contains(&name.as_str());
				if native {
					if model_ceiling.contains(&name.as_str()) {
						tools.push(name);
					}
				} else if root_mcp.is_empty() || selected_mcp.contains(&name) {
					tools.push(name);
				}
			}
		}
	}
	if !git {
		tools.retain(|name| !GIT_REQUIRED_TOOL_NAMES.contains(&name.as_str()));
	}
	// With nothing to draw with anywhere, the tool would only fail.
	if !images {
		tools.retain(|name| name != "image_gen");
	}
	tools
}

#[cfg(test)]
mod tests {
	use super::*;

	/// The analysis tools the registry mounts at the root are root tools: `/ach` tells the user
	/// to ask for the `ach` tool, the docs tell a run of the model's own to weigh a decision
	/// with `decide`, and `watch` keeps a source read again on its own. They ride the ceilings
	/// that hold them: the presets and every Custom model see all three, the smallest ceiling
	/// stays as it was designed, and the Mayor list keeps its own.
	#[test]
	fn the_standard_root_list_offers_ach_decide_and_watch_to_the_ceilings_that_hold_them() {
		let swarm = SwarmConfig::default();
		let models = [
			ModelSpec::Kimi,
			ModelSpec::Glm,
			ModelSpec::Custom("probe".to_string()),
		];
		for model in &models {
			let tools = root_tools(OrchestratorMode::Standard, &swarm, &[], model, true, true);
			for name in ["ach", "decide", "watch"] {
				assert!(
					tools.iter().any(|tool| tool == name),
					"{model:?} is not offered {name}"
				);
			}
		}
		let cheap = root_tools(
			OrchestratorMode::Standard,
			&swarm,
			&[],
			&ModelSpec::Cheap,
			true,
			true,
		);
		for name in ["ach", "decide", "watch"] {
			assert!(!cheap.iter().any(|tool| tool == name), "cheap got {name}");
		}
		for name in ["ach", "decide", "watch"] {
			assert!(
				!MAYOR_NATIVE_TOOL_NAMES.contains(&name),
				"the Mayor list took {name}"
			);
		}
	}

	/// A tool is offered where the root's list and the model's ceiling both hold it. The model on
	/// this machine reaches no pack, so every tool its ceiling names is on the root's list:
	/// `image_read` sat mounted and in the ceilings without being offered.
	#[test]
	fn every_tool_the_model_on_this_machine_may_be_offered_is_on_the_root_list() {
		for name in profiles::LOCAL_SEEING {
			assert!(
				ROOT_STANDARD_TOOL_NAMES.contains(name),
				"{name} is in a ceiling and not on the root's list, so it is never offered"
			);
		}
		// The presets are offered it, and the smallest ceiling is not.
		for model in [ModelSpec::Kimi, ModelSpec::Glm] {
			let tools = root_tools(
				OrchestratorMode::Standard,
				&SwarmConfig::default(),
				&[],
				&model,
				true,
				true,
			);
			assert!(
				tools.iter().any(|tool| tool == "image_read"),
				"{model:?} is not offered image_read"
			);
		}
		for model in [ModelSpec::Cheap, ModelSpec::Hy4] {
			let tools = root_tools(
				OrchestratorMode::Standard,
				&SwarmConfig::default(),
				&[],
				&model,
				true,
				true,
			);
			assert!(
				!tools.iter().any(|tool| tool == "image_read"),
				"{model:?} is offered image_read"
			);
		}
	}
}
