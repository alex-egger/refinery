#![forbid(unsafe_code)]

//! Model Context Protocol (MCP) child-process client hub.
//!
//! The parts: [`spec`] is the declarative spec of a server and the built-in defaults, `hub`
//! spawns the servers and holds the connections, `hold` keeps the ones that wait for the
//! user's ok, and `catalog` keeps the shared catalog and decides who sees which of the
//! advertised tools.

pub use catalog::validate_root_mcp_selectors;
pub use catalog::{
	catalog_mcp_schema_metrics, clear_shared_mcp_catalog, publish_shared_mcp_catalog,
	root_exposed_mcp_tool_names, root_mcp_exposure, select_mcp_tool_names, select_mcp_tools,
	set_root_mcp_exposure,
};
pub use hub::{McpBootEvent, McpHub};
pub use spec::McpServerSpec;

mod catalog;
/// The servers that wait for the user's ok before their first start in a run.
pub mod hold;
mod hub;
use refinery_base::spec;

/// Normalize a configured server name into a stable identifier for the
/// internal client/tool maps (safe for tool namespaces and lookups).
pub fn sanitize_id(raw: &str) -> String {
	let mut id = String::with_capacity(raw.len());
	for ch in raw.chars() {
		if ch.is_ascii_alphanumeric() {
			id.push(ch.to_ascii_lowercase());
		} else if !id.ends_with('_') {
			id.push('_');
		}
	}
	id.trim_matches('_').to_owned()
}

#[cfg(test)]
mod tests;
