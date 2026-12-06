//! Fail-closed preservation and acceptance-test gates around Refinery bisection.
//!
//! Submodules:
//! - [`host`]: dirty-host preflight guard, actionable status summaries, and Refinery worktree root validation.
//! - [`preservation`]: guard against resetting away unlanded Refinery commits; backup/reset of journalled stale tips.
//! - [`acceptance`]: per-task acceptance filter gate after full-suite verification.

mod acceptance;
mod host;
mod preservation;

#[cfg(test)]
mod test_support;
#[cfg(test)]
mod tests;

pub(super) use acceptance::acceptance_gate;
pub(super) use host::{
	ensure_host_tree_clean, ensure_refinery_crate_root, host_status_summary,
};
pub(super) use preservation::{
	backup_refinery_tip, ensure_refinery_branch_is_landable, ensure_refinery_worktree_clean,
	refinery_tip, reset_refinery_tip,
};
#[cfg(test)]
pub(super) use preservation::{list_backup_refs, refinery_worktree_path};
