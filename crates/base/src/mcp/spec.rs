//! The declarative spec of an external stdio MCP server, and the servers connected at startup
//! when a configuration names none.

use std::{borrow::Cow, collections::BTreeMap};

use serde::{Deserialize, Serialize};

/// Where a server spec came from, which decides how much it is trusted. A repository is
/// something a session can arrive at by `git clone`, so a server its own configuration brings
/// waits for the user before it runs, while the ones the user set up themselves do not.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum McpOrigin {
	/// The set built into the binary, read from a table nobody here wrote.
	BuiltIn,
	/// The user's own configuration file (`config.toml` or `~/.env.toml`). This is what a spec
	/// read from a table carries until the loader says which file the table came from.
	#[default]
	User,
	/// The workspace's own `.env.toml`, which arrives with whatever was cloned.
	Project,
}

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
	/// Extra environment variables injected into the MCP child process. An entry here is the
	/// user's own choice, and is passed to the child whatever this run's keys are.
	#[serde(default)]
	pub env: BTreeMap<String, String>,
	/// Which file the spec was read from.
	#[serde(default)]
	pub origin: McpOrigin,
}

impl McpServerSpec {
	pub const fn new_static(name: &'static str, command: &'static str) -> Self {
		Self {
			name: Cow::Borrowed(name),
			command: Cow::Borrowed(command),
			disabled: false,
			env: BTreeMap::new(),
			origin: McpOrigin::BuiltIn,
		}
	}
}

/// Default MCP servers connected at startup when `mcp_servers` is omitted in `.env.toml`.
///
/// Each package is pinned to the exact version its registry published when the pin was written,
/// because a floating tag runs whatever the package's next release brings, as code, into every
/// session that turns the server on. Versions read from the npm and PyPI registries.
pub const DEFAULT_MCP_SERVERS: &[McpServerSpec] = &[
	// PyPI `ddgs` 9.16.1, read 2026-12-14. Run through `uvx` so the version decides, where the
	// bare binary on `PATH` would run whichever one was installed last.
	McpServerSpec::new_static("ddgs", "uvx --from ddgs==9.16.1 ddgs mcp"),
	// PyPI `mcp-server-time` 2026.12.5, read 2026-12-14.
	McpServerSpec::new_static("time", "uvx mcp-server-time==2026.12.5"),
	// npm `chrome-devtools-mcp` 1.16.0, read 2026-12-14.
	McpServerSpec::new_static(
		"cdp",
		"npx -y chrome-devtools-mcp@1.16.0 --no-usage-statistics --executable-path /usr/bin/chromium-browser",
	),
	// npm `@modelcontextprotocol/server-sequential-thinking` 2.2.1, read 2026-12-14.
	McpServerSpec::new_static(
		"sequential_thinking",
		"npx -y @modelcontextprotocol/server-sequential-thinking@2.2.1",
	),
	// PyPI `openosint` 2.40.0, read 2026-12-14; `openosint-mcp` is the script it installs.
	McpServerSpec::new_static("open_osint", "uvx --from openosint==2.40.0 openosint-mcp"),
];

#[cfg(test)]
mod tests;
