//! The layout of the repository a workspace sits in.

use std::path::PathBuf;

/// Resolved Git layout for the host workspace.
#[derive(Debug, Clone)]
pub struct RepoLayout {
	/// Top-level working directory of the host Git checkout (`git rev-parse --show-toplevel`).
	pub git_root: PathBuf,
	/// Shared Git common directory (`git rev-parse --git-common-dir`), resolved to an absolute path.
	pub git_common_dir: PathBuf,
	/// Relative offset from `git_root` to the Cargo crate / workspace directory (`""` when at repo root).
	pub crate_rel_path: PathBuf,
	/// Directory housing managed worktrees (`<git_root>/.loop-worktrees`).
	pub worktrees_base: PathBuf,
}
