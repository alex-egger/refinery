//! The shared catalog of connected MCP tools, the root's exposure selectors, and the selection
//! and validation of what the servers advertise.

use std::{
	collections::BTreeMap,
	sync::{LazyLock, RwLock},
};

use rig::tool::DynamicTool;

use refinery_base::Error;
use refinery_base::Result;

use super::sanitize_id;
static SHARED_MCP_CATALOG: LazyLock<RwLock<BTreeMap<String, Vec<DynamicTool>>>> =
	LazyLock::new(|| RwLock::new(BTreeMap::new()));

/// Publish the connected MCP server → tools catalog so dynamic subagents and Mayor mode
/// can selectively expose only permitted MCP servers/tools without restarting child servers.
pub fn publish_shared_mcp_catalog(by_server: &BTreeMap<String, Vec<DynamicTool>>) {
	if let Ok(mut guard) = SHARED_MCP_CATALOG.write() {
		*guard = by_server.clone();
	}
}

pub fn clear_shared_mcp_catalog() {
	publish_shared_mcp_catalog(&BTreeMap::new());
}

/// Select cloned [`DynamicTool`] handles matching `selectors`.
///
/// Each selector in `selectors` may be:
/// - `"*"` / `"all"` → all connected MCP tools
/// - `"none"` / `""` → ignored
/// - An MCP server name/id (e.g. `"ddgs"`, `"sequential_thinking"`, `"time"`) → all tools from that server
/// - An exact MCP tool name (e.g. `"search_text"`, `"sequentialthinking"`) → that individual tool
pub fn select_mcp_tools(selectors: &[String]) -> Vec<DynamicTool> {
	if selectors.is_empty() {
		return Vec::new();
	}
	let Ok(catalog) = SHARED_MCP_CATALOG.read() else {
		return Vec::new();
	};
	select_from_catalog(&catalog, selectors)
}

/// Resolve MCP tool names matching `selectors` (used by Mayor `RequestPatch::active_tools`).
pub fn select_mcp_tool_names(selectors: &[String]) -> Vec<String> {
	select_mcp_tools(selectors)
		.into_iter()
		.map(|t| t.name().as_str().to_string())
		.collect()
}

static ROOT_MCP_EXPOSURE: LazyLock<RwLock<Vec<String>>> =
	LazyLock::new(|| RwLock::new(Vec::new()));

/// Set the configured root MCP exposure selectors.
pub fn set_root_mcp_exposure(exposure: Vec<String>) {
	if let Ok(mut guard) = ROOT_MCP_EXPOSURE.write() {
		*guard = exposure;
	}
}

/// Current root MCP exposure selectors (empty = legacy expose-all).
pub fn root_mcp_exposure() -> Vec<String> {
	ROOT_MCP_EXPOSURE
		.read()
		.map(|g| g.clone())
		.unwrap_or_default()
}

/// Return all MCP tool names currently registered across all connected servers in the catalog.
fn all_catalog_mcp_tool_names() -> Vec<String> {
	let Ok(catalog) = SHARED_MCP_CATALOG.read() else {
		return Vec::new();
	};
	catalog
		.values()
		.flatten()
		.map(|t| t.name().as_str().to_string())
		.collect()
}

/// Resolve MCP tools exposed at root according to `selectors`.
/// When `selectors` is empty, exposes all connected MCP tools (legacy expose-all).
pub fn root_exposed_mcp_tool_names(selectors: &[String]) -> Vec<String> {
	if selectors.is_empty() {
		all_catalog_mcp_tool_names()
	} else {
		select_mcp_tool_names(selectors)
	}
}

/// Validate selector names against an MCP catalog.
///
/// Accepted selectors:
/// - `"*"` or `"all"`
/// - `"none"` or `""`
/// - A server name in the catalog (e.g. `"ddgs"`, `"time"`)
/// - An exact tool name in the catalog (e.g. `"search_text"`)
///
/// Any unknown selector produces an error.
fn validate_mcp_selectors(
	selectors: &[String],
	catalog: &BTreeMap<String, Vec<DynamicTool>>,
) -> Result<()> {
	for raw in selectors {
		let trimmed = raw.trim();
		if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("none") {
			continue;
		}
		if trimmed == "*" || trimmed.eq_ignore_ascii_case("all") {
			continue;
		}
		let san = sanitize_id(trimmed);
		if !san.is_empty() && catalog.contains_key(&san) {
			continue;
		}
		let matches_tool = catalog
			.values()
			.flatten()
			.any(|t| t.name().as_str() == trimmed);
		if matches_tool {
			continue;
		}
		return Err(format!(
			"unknown root MCP selector `{trimmed}`: does not match any connected MCP server or tool name"
		)
		.into());
	}
	Ok(())
}

/// Validate root MCP selectors against the process-wide shared MCP catalog.
pub fn validate_root_mcp_selectors(selectors: &[String]) -> Result<()> {
	// A poisoned lock's error holds the guard, which is not `Send`: it cannot be kept, only said.
	let catalog = SHARED_MCP_CATALOG
		.read()
		.map_err(|poison| Error::from(format!("catalog lock poisoned: {poison}")))?;
	validate_mcp_selectors(selectors, &catalog)
}

/// Return `(tool_name, schema_bytes)` for all tools in the shared catalog.
pub fn catalog_mcp_schema_metrics() -> Vec<(String, usize)> {
	let Ok(catalog) = SHARED_MCP_CATALOG.read() else {
		return Vec::new();
	};
	let mut out = Vec::new();
	for tool in catalog.values().flatten() {
		let def = tool.definition();
		let bytes = refinery_base::json_serialized_len(&def);
		out.push((def.name.to_string(), bytes));
	}
	out
}

fn select_from_catalog(
	catalog: &BTreeMap<String, Vec<DynamicTool>>,
	selectors: &[String],
) -> Vec<DynamicTool> {
	let mut include_all = false;
	let mut server_ids = std::collections::BTreeSet::new();
	let mut exact_tools = std::collections::BTreeSet::new();

	for raw in selectors {
		let trimmed = raw.trim();
		if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("none") {
			continue;
		}
		if trimmed == "*" || trimmed.eq_ignore_ascii_case("all") {
			include_all = true;
			break;
		}
		let san = sanitize_id(trimmed);
		if !san.is_empty() && catalog.contains_key(&san) {
			server_ids.insert(san);
		} else {
			exact_tools.insert(trimmed.to_string());
		}
	}

	let mut out = Vec::new();
	let mut seen = std::collections::BTreeSet::new();
	for (srv_id, tools) in catalog {
		let take_server = include_all || server_ids.contains(srv_id);
		for tool in tools {
			let tname = tool.name().as_str();
			if (take_server || exact_tools.contains(tname)) && seen.insert(tname.to_string()) {
				out.push(tool.clone());
			}
		}
	}
	out
}
