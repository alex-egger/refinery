//! Git worktree isolation (`.loop-worktrees/` on `loop/task-*` branches) for concurrent Polecat workers.
//!
//! Keeps all state natively in Git:
//! - Resolves both standalone Git repositories and Cargo workspace subdirectories inside larger monorepos.
//! - Registers `.loop-worktrees/` in `<git-common-dir>/info/exclude` so `git status` stays clean without
//!   mutating tracked `.gitignore` files.
//! - Serializes worktree creation/removal and commits worker edits with deterministic author/no-gpg flags
//!   so isolated commits succeed in headless/CI environments without global Git identity setup.

mod commit;
mod lease;
mod naming;
mod provision;
mod registry;
mod status;
#[cfg(test)]
mod test_support;
mod types;

use crate::loop_v1::tools::workspace::{git, repo, scope};

pub use crate::loop_v1::tools::workspace::RepoLayout;
pub use commit::{
	commit_worktree_changes, host_patch_checkpoint_eligible, inspect_uncommitted_worktree,
	land_verified_host_patch, take_worktree_commit_snapshot, validate_host_patch_message,
};
pub use lease::{HostWriteLease, acquire_host_write_lease, is_host_write_lease_held};
pub use provision::{create_task_worktree, prepare_refinery_worktree};
pub(crate) use registry::worktree_is_actionable;
pub use registry::{list_managed_worktrees, prune_managed_worktrees, remove_task_worktree};
pub use repo::{resolve_repo_layout, workspace_is_git_repo};
pub use scope::{
	TaskScope, normalize_repo_changed_path, normalize_task_scope_path, path_in_scope,
};
pub(crate) use status::classify_porcelain_paths;
pub use status::{
	capture_host_baseline, diff_host_baseline, head_commit_sha, host_tree_status,
	is_host_tree_clean,
};
/// The badge a verified host patch wears, for the tests.
#[cfg(test)]
pub use types::HOST_PATCH_VERIFIED_BADGE;
pub use types::{
	HostPatchOutcome, HostPatchPlan, HostPatchVerification, ManagedWorktreeInfo,
	WorktreeMergeClass,
};
pub use types::{TaskWorktree, WorktreeCommitOutcome};

pub(crate) use git::run_git;
pub(crate) use naming::REFINERY_BRANCH;

#[cfg(test)]
pub(crate) mod tests;
