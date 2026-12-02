//! Data types shared by the Git worktree helpers.

use std::path::PathBuf;

use crate::loop_v1::build_info::SourceRevision;
use serde::Serialize;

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

/// Active Git worktree provisioned for a single Polecat / subagent task.
#[derive(Debug, Clone)]
pub struct TaskWorktree {
	pub slug: String,
	pub branch: String,
	pub worktree_git_root: PathBuf,
	pub worktree_crate_root: PathBuf,
	pub base_commit: String,
}

/// Summary of committing a worker's isolated Git worktree upon task completion.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorktreeCommitOutcome {
	/// Worker made no file edits and created no commits ahead of `base_commit`.
	NoChanges,
	/// One or more commits exist on `branch` ahead of `base_commit`.
	Committed {
		branch: String,
		commit_sha: String,
		changed_files: Vec<String>,
		diff_stat: String,
	},
}

/// Full-verification marker required before any host patch commit.
pub const HOST_PATCH_VERIFIED_BADGE: &str = "[workspace verified ✓]";

/// Proof boundary supplied to the Git-only host patch landing core.
///
/// Constructed only from the output of a real unfiltered `cargo_verify` run; a filtered/targeted
/// run never contains the marker and is rejected here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostPatchVerification {
	badge: String,
}

impl HostPatchVerification {
	pub fn from_verifier_output(output: &str) -> Result<Self, String> {
		if !output.contains(HOST_PATCH_VERIFIED_BADGE) {
			return Err(format!(
				"host patch refuses to commit without a full unfiltered verification ({HOST_PATCH_VERIFIED_BADGE})"
			));
		}
		Ok(Self {
			badge: HOST_PATCH_VERIFIED_BADGE.to_string(),
		})
	}

	pub fn badge(&self) -> &str {
		&self.badge
	}
}

/// Read-only preflight snapshot of the active primary host workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostPatchPlan {
	pub workspace_root: PathBuf,
	pub git_root: PathBuf,
	pub crate_rel_path: PathBuf,
	pub head: String,
	pub branch: String,
	/// Relevant NUL-delimited porcelain status under the workspace pathspec, for equality rechecks.
	pub relevant_status: String,
	/// Workspace-relative dirty paths (tracked edits, deletions, and untracked files).
	pub dirty: Vec<String>,
	/// Workspace-relative paths that were already staged before the landing operation.
	pub staged_in_workspace: Vec<String>,
	/// Repository-relative staged paths outside the workspace that must be preserved untouched.
	pub staged_outside_workspace: Vec<String>,
}

/// Successful outcome of a guarded root-only host patch commit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostPatchOutcome {
	pub commit_sha: String,
	pub branch: String,
	pub checkpoint_name: String,
	pub changed_file_count: usize,
	pub changed_files: Vec<String>,
	pub changed_files_omitted: usize,
	pub diff_stat: String,
	pub verified_badge: String,
	pub source_revision: SourceRevision,
}

/// Git-ancestry classification for a managed worktree branch.
///
/// `Unknown` is deliberately actionable: a failed or missing classification must never be
/// reported as landed or as safe to leave untouched.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WorktreeMergeClass {
	Merged,
	Candidate,
	#[default]
	Unknown,
}

/// Snapshot entry returned by [`super::registry::list_managed_worktrees`].
#[derive(Debug, Clone, Serialize)]
pub struct ManagedWorktreeInfo {
	pub path: PathBuf,
	pub branch: String,
	pub head_sha: String,
	pub is_refinery: bool,
	pub dirty: bool,
	pub merge_class: WorktreeMergeClass,
}
