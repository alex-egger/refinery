//! Unit tests for the Git worktree helpers.

use refinery_base::Error;
use refinery_base::build_info::SourceRevision;
use refinery_base::paths::CanonicalizeExt;
use refinery_tools::workspace::{SwarmTaskContext, with_task_workspace};
use std::{fs, path::Path};

use super::commit::{land_verified_host_patch_with_source_reader, plan_host_patch};
use super::naming::launch_instance_id;
use super::types::WorktreeCommitOutcome;
use super::{
	HOST_PATCH_VERIFIED_BADGE, HostPatchPlan, HostPatchVerification, TaskScope,
	acquire_host_write_lease, capture_host_baseline, commit_worktree_changes,
	create_task_worktree, diff_host_baseline, head_commit_sha, host_patch_checkpoint_eligible,
	is_host_write_lease_held, list_managed_worktrees, normalize_task_scope_path,
	path_in_scope, prepare_refinery_worktree, prune_managed_worktrees, remove_task_worktree,
	resolve_repo_layout, run_git, validate_host_patch_message,
};

// Preserved path used by Refinery/guard tests: worktree::tests::init_temp_git_repo.
pub(crate) use super::test_support::init_temp_git_repo;
fn land_verified_host_patch<F>(
	workspace_root: &Path,
	message: &str,
	verification: &HostPatchVerification,
	checkpoint: F,
) -> Result<super::types::HostPatchOutcome, Error>
where
	F: FnOnce(&HostPatchPlan) -> Result<String, Error>,
{
	let expected = SourceRevision::new("fnv1a64:test-only", 0);
	let injected = expected.clone();
	land_verified_host_patch_with_source_reader(
		workspace_root,
		message,
		verification,
		&expected,
		checkpoint,
		move |_| Some(injected.clone()),
	)
}

// ── Root-only host patch landing core tests (temporary repos only) ───────────

fn verified_boundary() -> HostPatchVerification {
	HostPatchVerification::from_verifier_output(&format!(
		"cargo verify: ok (fmt ✓ · check ✓ · test ✓) {HOST_PATCH_VERIFIED_BADGE}"
	))
	.expect("full verification marker")
}

fn test_checkpoint(_plan: &HostPatchPlan) -> Result<String, Error> {
	Ok("test-host-patch-checkpoint".to_string())
}

mod host_patch;
mod lifecycle;
mod refinery;
mod scope;
