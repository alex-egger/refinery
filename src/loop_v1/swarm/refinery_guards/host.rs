//! Host checkout preservation: fail-closed dirty-tree preflight before Refinery runs.

use crate::Result;
use crate::loop_v1::paths::CanonicalizeExt;
use crate::loop_v1::swarm::worktree::{RepoLayout, host_tree_status, is_host_tree_clean};

/// Compact, actionable description of a dirty host status for error messages.
pub(in crate::loop_v1::swarm) fn host_status_summary(status: &str) -> String {
	let mut paths: Vec<String> = status
		.lines()
		.take(8)
		.map(|line| {
			let path = line.get(3..).unwrap_or(line).trim();
			path.rsplit_once(" -> ")
				.map(|(_, dest)| dest.trim())
				.unwrap_or(path)
				.to_string()
		})
		.collect();
	let total = status.lines().count();
	if total > paths.len() {
		paths.push(format!("+{} more", total - paths.len()));
	}
	paths.join(", ")
}

/// Fail closed before any Refinery or worktree mutation if the host checkout is dirty.
///
/// Both tracked edits and untracked non-ignored files are rejected. The caller must run this
/// before preparing/resetting a worktree or touching any ref so a dirty host can never be
/// stashed, reset, or fast-forwarded out from under the user.
pub(in crate::loop_v1::swarm) fn ensure_host_tree_clean(layout: &RepoLayout) -> Result<()> {
	if is_host_tree_clean(&layout.git_root)? {
		return Ok(());
	}
	let status = host_tree_status(&layout.git_root)?;
	let count = status.lines().count();
	Err(format!(
		"Refinery refuses to run with a dirty host working tree ({count} path(s): {}). Commit or stash your changes (see `git status --short`) and retry. No Refinery worktree, branch, or host ref was touched.",
		host_status_summary(&status)
	)
	.into())
}

/// Acceptance filters and the default verifier must run inside the dedicated Refinery worktree.
pub(in crate::loop_v1::swarm) fn ensure_refinery_crate_root(
	layout: &RepoLayout,
	crate_root: &std::path::Path,
) -> std::result::Result<(), String> {
	let canonical = crate_root
		.canonicalize_plain()
		.unwrap_or_else(|_| crate_root.to_path_buf());
	let refinery_root = layout
		.worktrees_base
		.join("_refinery")
		.canonicalize_plain()
		.unwrap_or_else(|_| layout.worktrees_base.join("_refinery"));
	if !canonical.starts_with(&refinery_root) {
		return Err(format!(
			"Refusing acceptance filter root outside the dedicated Refinery worktree: {}",
			canonical.display()
		));
	}
	let host_crate_root = layout
		.git_root
		.join(&layout.crate_rel_path)
		.canonicalize_plain()
		.unwrap_or_else(|_| layout.git_root.join(&layout.crate_rel_path));
	if canonical == host_crate_root {
		return Err(
			"Refusing to run acceptance filters against the host crate root".to_string(),
		);
	}
	Ok(())
}
