//! Which tools a session is offered: the Standard and Mayor ceilings, the tools a git
//! repository has to be there for, and the root allowlists built from them.

use super::{ROOT_NATIVE_TOOL_NAMES, profiles};
use refinery_base::ModelSpec;
use refinery_base::{OrchestratorMode, SwarmConfig};
use refinery_mcp::{root_exposed_mcp_tool_names, select_mcp_tool_names};

/// Focused Standard-mode ceiling before applying the model-specific intersection.
const ROOT_STANDARD_TOOL_NAMES: &[&str] = pack![
	FILESYSTEM,
	CODE_READ,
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
	WEB,
	"csv_profile",
	"dns_lookup",
	"tls_cert",
	"http_headers",
	"skill",
	"recall",
	"remember",
	"scratchpad",
	"ooda",
	SOURCES,
	"ach",
	"decide",
	"watch",
	"pdf_read",
	"pdf_write",
	"shell",
	"image_gen",
	"image_read",
];

/// Exact tool allowlist enforced on every completion turn when `OrchestratorMode::Mayor` is active.
///
/// Direct file mutation (`write_file`, `patch_lines`, `append_file`, `delete_file`, `move_file`,
/// `create_directory`, `refactor_rename`) and heavy local Cargo builds (`cargo_test`, `cargo_verify`,
/// `cargo_fmt`) are withheld so the Mayor leads purely via orientation + Swarm Convoys/Delegation.
pub fn mayor_allowed_tool_names(cfg: &SwarmConfig) -> Vec<String> {
	let mut allowed: Vec<String> = vec![
		"read_directory",
		"read_file",
		"file_outline",
		"web_fetch",
		"docs_search",
		"pdf_read",
		"skill",
		"recall",
		"remember",
		"scratchpad",
		"ooda",
		"grep",
		"find_symbol",
		"ast_query",
		"inspect_crate",
		"workspace_diff",
		"checkpoint_workspace",
		"delegate_task",
		"swarm_orchestrate",
		"escalate_blocker",
	]
	.into_iter()
	.map(str::to_string)
	.collect();

	for mcp_tool in select_mcp_tool_names(&cfg.mayor_mcp_allowlist) {
		if !allowed.contains(&mcp_tool) {
			allowed.push(mcp_tool);
		}
	}
	allowed
}

/// How many of `names` are native tools. The rest came from MCP servers.
pub fn native_count(names: &[String]) -> usize {
	names
		.iter()
		.filter(|name| ROOT_NATIVE_TOOL_NAMES.contains(&name.as_str()))
		.count()
}

/// Tools that need a git repository: a worker's worktree, a convoy, a landing. Outside one they
/// are not offered at all.
pub const GIT_REQUIRED_TOOL_NAMES: &[&str] =
	&["delegate_task", "swarm_orchestrate", "commit_host_patch"];

/// Exact native allowlist enforced on every completion turn when `OrchestratorMode::Mayor` is active.
pub const MAYOR_NATIVE_TOOL_NAMES: &[&str] = pack![
	FILESYSTEM,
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
	WEB,
	"csv_profile",
	"dns_lookup",
	"tls_cert",
	"http_headers",
	"skill",
	"recall",
	"remember",
	"scratchpad",
	"ooda",
	"pdf_read",
];

/// Effective root tool catalog: native tools plus the root MCP exposure allowlist. For the
/// tests, here and in the crates above.
#[cfg(any(test, feature = "test-support"))]
pub fn root_allowed_tool_names(
	mode: OrchestratorMode,
	swarm: &SwarmConfig,
	root_mcp: &[String],
) -> Vec<String> {
	root_allowed_tool_names_for_model(mode, swarm, root_mcp, &ModelSpec::Kimi)
}

pub fn root_allowed_tool_names_for_model(
	mode: OrchestratorMode,
	swarm: &SwarmConfig,
	root_mcp: &[String],
	model: &ModelSpec,
) -> Vec<String> {
	// One gate for both ways a session runs without the repository's tools: outside a
	// repository, and degraded because the convoy state could not be opened at boot.
	let git = refinery_tools::workspace::repo::git_backed_features_available();
	let images = refinery_image::available();
	root_tools(mode, swarm, root_mcp, model, git, images)
}

/// The same, with both questions answered: whether the workspace is a git repository decides
/// if the tools that need one are on the list, and whether anything here can draw an image
/// decides if `image_gen` is.
pub fn root_tools(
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
			for name in mayor_allowed_tool_names(swarm) {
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
	// The last word is the run's own: what a lab run switched out is offered nowhere, so the
	// subtraction is the final step of every list this crate finishes.
	super::switches::apply(tools)
}

#[cfg(test)]
mod tests;
