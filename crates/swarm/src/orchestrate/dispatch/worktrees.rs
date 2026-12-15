//! The managed worktrees: what the harness is holding, and pruning what it no longer needs.

use crate::worktree::{list_managed_worktrees, prune_managed_worktrees};
use refinery_tools::workspace::WORKSPACE_ROOT;

use super::super::args::SwarmOrchestrateArgs;
use super::super::render::{compact_worktrees, render_compact_worktrees};
use super::{wants_compact, wants_json};
use refinery_base::Error;

/// Every managed worktree, compact by default, or as JSON when asked.
pub(super) fn list(args: &SwarmOrchestrateArgs) -> Result<String, Error> {
	let worktrees = list_managed_worktrees(&WORKSPACE_ROOT)?;
	if wants_json(args) {
		let payload = if wants_compact(args) {
			serde_json::to_string_pretty(&compact_worktrees(&worktrees))
		} else {
			serde_json::to_string_pretty(&worktrees)
		};
		return payload.map_err(|e| e.to_string()).map_err(Error::from);
	}
	if worktrees.is_empty() && !wants_compact(args) {
		return Ok("No managed `.loop-worktrees` worktrees.".to_string());
	}
	if wants_compact(args) {
		return Ok(render_compact_worktrees(&worktrees));
	}
	Ok(worktrees
		.iter()
		.map(|wt| {
			format!(
				"{}  {}  {}{}{}",
				wt.branch,
				wt.head_sha,
				wt.path.display(),
				if wt.dirty { "  [dirty]" } else { "" },
				if wt.is_refinery { "  [refinery]" } else { "" }
			)
		})
		.collect::<Vec<_>>()
		.join("\n"))
}

/// Prune managed worktrees, preserving unmerged clean branches and dirty worktrees unless
/// `force=true`.
pub(super) fn prune(args: &SwarmOrchestrateArgs) -> Result<String, Error> {
	let removed = prune_managed_worktrees(&WORKSPACE_ROOT, args.force.unwrap_or(false))?;
	Ok(format!(
		"Pruned {removed} managed worktree(s). Unmerged clean branches and dirty worktrees are preserved unless force=true."
	))
}
