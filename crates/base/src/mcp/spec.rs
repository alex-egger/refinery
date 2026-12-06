//! The declarative spec of an external stdio MCP server, and the servers connected at startup
//! when a configuration names none.

use std::{borrow::Cow, collections::BTreeMap};

use serde::{Deserialize, Serialize};
/// Declarative specification for an external stdio MCP server process.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpServerSpec {
	/// Short identifier displayed in status banners and `/tools`.
	pub name: Cow<'static, str>,
	/// Whitespace-delimited command line used to spawn the stdio MCP server.
	pub command: Cow<'static, str>,
	/// When true, the server is parsed but never spawned at startup.
	#[serde(default)]
	pub disabled: bool,
	/// Extra environment variables injected into the MCP child process.
	#[serde(default)]
	pub env: BTreeMap<String, String>,
}

impl McpServerSpec {
	pub const fn new_static(name: &'static str, command: &'static str) -> Self {
		Self {
			name: Cow::Borrowed(name),
			command: Cow::Borrowed(command),
			disabled: false,
			env: BTreeMap::new(),
		}
	}
}

/// Default MCP servers connected at startup when `mcp_servers` is omitted in `.env.toml`.
pub const DEFAULT_MCP_SERVERS: &[McpServerSpec] = &[
	McpServerSpec::new_static("ddgs", "ddgs mcp"),
	McpServerSpec::new_static("time", "uvx mcp-server-time"),
	McpServerSpec::new_static(
		"cdp",
		"npx -y chrome-devtools-mcp@latest --no-usage-statistics --executable-path /usr/bin/chromium-browser",
	),
	McpServerSpec::new_static(
		"sequential_thinking",
		"npx -y @modelcontextprotocol/server-sequential-thinking",
	),
	McpServerSpec::new_static("open_osint", "uvx --from openosint openosint-mcp"),
];

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn browser_command_exposes_full_cdp_tool_catalog() {
		let command = &DEFAULT_MCP_SERVERS
			.iter()
			.find(|spec| spec.name == "cdp")
			.expect("built-in CDP MCP server")
			.command;
		assert!(!command.contains("--slim"));
		assert!(command.contains("--no-usage-statistics"));
	}
}
