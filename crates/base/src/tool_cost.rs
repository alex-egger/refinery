//! What a tool's own run cost, published on the call so a hook can ledger it.

use serde::{Deserialize, Serialize};

/// What one tool call cost, in dollars, as the tool itself learned it while running.
///
/// A tool that prices itself publishes this onto its call with
/// [`rig::tool::ToolContext::insert_result`], and the call carries it to the hooks beside its
/// result: typed, and without the tool or the hook sharing any state. Nothing published means
/// nobody priced the call, which is what the ledger keeps as no cost either.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ToolCostUsd(
	/// The dollars the tool's own run charged, when the service said or its price list does.
	pub f64,
);

impl rig::tool::ContextValue for ToolCostUsd {
	/// The slot this value lives under, namespaced so a host's other values keep out.
	const KEY: &'static str = "refinery.tool_cost_usd";
}

#[cfg(test)]
mod tests;
