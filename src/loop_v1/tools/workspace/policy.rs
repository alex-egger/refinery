//! The bounded per-task tool policy a swarm task may be offered.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

/// Maximum entries allowed in native or MCP selector lists.
pub const MAX_POLICY_ENTRIES: usize = 64;
/// Maximum character length of a single tool name or selector.
pub const MAX_TOOL_NAME_CHARS: usize = 128;

/// Small, bounded, serde-compatible per-task tool policy.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TaskToolPolicy {
	/// Optional native tool narrowing. Must be a subset of the compiled [`CompiledToolPack`].
	/// If `None`, all tools permitted by the role and depth are available.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub native_tools: Option<Vec<String>>,

	/// Optional MCP selectors (e.g. server names, tool names, or `"*"`).
	/// May only select within the configured `worker_mcp_ceiling` and live catalog.
	/// If `None` or empty, no MCP tools are exposed.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub mcp_tools: Option<Vec<String>>,
}

impl TaskToolPolicy {
	/// Sanitize, trim, dedup, and enforce bounds on policy entries.
	pub fn sanitized(mut self) -> Self {
		self.native_tools = self.native_tools.map(|list| {
			let mut set = BTreeSet::new();
			list.into_iter()
				.map(|s| s.trim().to_string())
				.filter(|s| !s.is_empty() && s.len() <= MAX_TOOL_NAME_CHARS)
				.filter(|s| set.insert(s.clone()))
				.take(MAX_POLICY_ENTRIES)
				.collect()
		});
		self.mcp_tools = self.mcp_tools.map(|list| {
			let mut set = BTreeSet::new();
			list.into_iter()
				.map(|s| s.trim().to_string())
				.filter(|s| !s.is_empty() && s.len() <= MAX_TOOL_NAME_CHARS)
				.filter(|s| set.insert(s.clone()))
				.take(MAX_POLICY_ENTRIES)
				.collect()
		});
		self
	}
}
