//! Repository layout resolution and local (non-tracked) Git exclude maintenance.

use crate::loop_v1::paths::CanonicalizeExt;
use std::{
	fs,
	path::{Path, PathBuf},
};

use super::{git::run_git, types::RepoLayout};

pub(super) const WORKTREES_DIR_NAME: &str = ".loop-worktrees";
pub(super) const REFINERY_DIR_NAME: &str = "_refinery";

/// Resolve the Git repository layout containing `host_workspace`.
pub fn resolve_repo_layout(host_workspace: &Path) -> Result<RepoLayout, String> {
	static HOST_LAYOUT: std::sync::OnceLock<Result<RepoLayout, String>> =
		std::sync::OnceLock::new();
	if host_workspace == crate::loop_v1::tools::workspace::WORKSPACE_ROOT.as_path() {
		return HOST_LAYOUT
			.get_or_init(|| resolve_repo_layout_uncached(host_workspace))
			.clone();
	}
	resolve_repo_layout_uncached(host_workspace)
}

fn resolve_repo_layout_uncached(host_workspace: &Path) -> Result<RepoLayout, String> {
	let canonical_ws = host_workspace.canonicalize_plain().map_err(|e| {
		format!(
			"failed to canonicalize workspace {}: {e}",
			host_workspace.display()
		)
	})?;

	let top = run_git(&canonical_ws, &["rev-parse", "--show-toplevel"])?;
	let git_root = PathBuf::from(&top)
		.canonicalize_plain()
		.unwrap_or_else(|_| PathBuf::from(&top));

	let common_raw = run_git(&canonical_ws, &["rev-parse", "--git-common-dir"])?;
	let common_candidate = PathBuf::from(&common_raw);
	let git_common_dir = if common_candidate.is_absolute() {
		common_candidate
	} else {
		canonical_ws.join(common_candidate)
	};
	let git_common_dir = git_common_dir
		.canonicalize_plain()
		.unwrap_or(git_common_dir);

	let crate_rel_path = canonical_ws
		.strip_prefix(&git_root)
		.map(Path::to_path_buf)
		.unwrap_or_default();

	let worktrees_base = git_root.join(WORKTREES_DIR_NAME);
	Ok(RepoLayout {
		git_root,
		git_common_dir,
		crate_rel_path,
		worktrees_base,
	})
}

/// Ensure `.loop-worktrees/` is present in `<git-common-dir>/info/exclude` so untracked noise never appears.
pub(super) fn ensure_git_exclude(layout: &RepoLayout) {
	let info_dir = layout.git_common_dir.join("info");
	if fs::create_dir_all(&info_dir).is_err() {
		return;
	}
	let exclude_file = info_dir.join("exclude");
	let needle = format!("/{WORKTREES_DIR_NAME}/");
	let existing = fs::read_to_string(&exclude_file).unwrap_or_default();
	if existing
		.lines()
		.any(|l| l.trim() == needle || l.trim() == WORKTREES_DIR_NAME)
	{
		return;
	}
	let mut updated = existing;
	if !updated.is_empty() && !updated.ends_with('\n') {
		updated.push('\n');
	}
	updated.push_str(&needle);
	updated.push('\n');
	let _ = fs::write(&exclude_file, updated);
}
