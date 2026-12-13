//! Guarded host fast-forward, merged worktree pruning, and shared outcome summaries.

use std::path::Path;

use crate::{
	refinery_guards::host_status_summary,
	worktree::{RepoLayout, head_commit_sha, host_tree_status, remove_task_worktree, run_git},
};
use refinery_tools::workspace::WORKSPACE_VERIFY;

use super::types::RefineryCandidate;
use refinery_base::Error;

/// Result of the guarded host fast-forward attempt.
pub(super) struct FastForwardResult {
	pub(super) fast_forwarded: bool,
	pub(super) skip_reason: Option<String>,
}

pub(super) fn fast_forward_host(
	layout: &RepoLayout,
	initial_head: &str,
	verified_sha: &str,
) -> Result<FastForwardResult, Error> {
	let short_sha = &verified_sha[..verified_sha.len().min(10)];
	let short = |sha: &str| sha[..sha.len().min(10)].to_string();

	// Recheck the host immediately before the only mutating step. If it moved or became dirty
	// during verification, skip the fast-forward instead of stashing/resetting host state.
	let mut fast_forwarded_host = false;
	let current_host_head = head_commit_sha(&layout.git_root)?;
	let host_status = host_tree_status(&layout.git_root)?;
	let skip_reason = if current_host_head != initial_head {
		Some(format!(
			"host HEAD moved from `{}` to `{}` while Refinery was verifying",
			short(initial_head),
			short(&current_host_head)
		))
	} else if !host_status.trim().is_empty() {
		Some(format!(
			"host working tree became dirty while Refinery was verifying ({}); commit or stash it and rerun",
			host_status_summary(&host_status)
		))
	} else {
		match run_git(&layout.git_root, &["merge", "--ff-only", verified_sha]) {
			Ok(_) => {
				fast_forwarded_host = true;
				WORKSPACE_VERIFY.clear_after_restore();
				None
			}
			Err(err) => Some(format!(
				"host fast-forward to `{short_sha}` was refused: {}",
				err.to_string()
					.lines()
					.next()
					.unwrap_or("git merge --ff-only failed")
			)),
		}
	};

	Ok(FastForwardResult {
		fast_forwarded: fast_forwarded_host,
		skip_reason,
	})
}

/// Prune only merged worktree directories; candidate branch refs are never deleted.
///
/// Failures are returned to the caller so they appear in the outcome summary instead of being
/// silently discarded.
pub(super) fn prune_merged_worktrees(
	host_workspace: &Path,
	landed_candidates: &[RefineryCandidate],
) -> Vec<String> {
	let mut failures = Vec::new();
	for cand in landed_candidates {
		if let Some(wt_root) = &cand.worktree_git_root
			&& let Err(err) = remove_task_worktree(host_workspace, wt_root, None, false)
		{
			failures.push(format!(
				"`{}` ({}): {}",
				cand.branch,
				wt_root.display(),
				err.to_string()
					.lines()
					.next()
					.unwrap_or("worktree prune failed")
			));
		}
	}
	failures
}

/// Summary for a batch that could not be landed (bisection or acceptance rejection).
pub(super) fn rejection_summary(
	failed_branches: &[(String, String)],
	initial_head: &str,
) -> String {
	let mut summary = format!(
		"Refinery rejected {} branch(es); workspace HEAD unchanged ({}).",
		failed_branches.len(),
		&initial_head[..initial_head.len().min(10)]
	);
	for (br, err) in failed_branches {
		let first_line = err.lines().next().unwrap_or("verification failed");
		summary.push_str(&format!("\n  ✗ `{br}`: {first_line}"));
	}
	summary
}

/// Summary for a fully verified batch, including any non-fatal post-land prune failures.
pub(super) fn success_summary(
	merged_branches: &[String],
	verified_sha: &str,
	fast_forwarded: bool,
	skip_reason: Option<&str>,
	failed_branches: &[(String, String)],
	prune_failures: &[String],
) -> String {
	let short_sha = &verified_sha[..verified_sha.len().min(10)];
	let mut summary = if fast_forwarded {
		format!(
			"Refinery verified & fast-forwarded {} branch(es) -> `{short_sha}`: {}",
			merged_branches.len(),
			merged_branches.join(", ")
		)
	} else {
		let reason = skip_reason.unwrap_or("host fast-forward preconditions were not met");
		format!(
			"Refinery verified {} branch(es) on `loop/refinery` (`{short_sha}`) but skipped fast-forward: {reason}. Verified commit and all candidate branches remain intact; no host reset/stash was performed: {}",
			merged_branches.len(),
			merged_branches.join(", ")
		)
	};
	if !failed_branches.is_empty() {
		summary.push_str(&format!(
			" ({} branch(es) isolated & rejected)",
			failed_branches.len()
		));
	}
	if !prune_failures.is_empty() {
		summary.push_str(&format!(
			"\n  ⚠ worktree prune failed for {} branch(es) (candidate refs were preserved):",
			prune_failures.len()
		));
		for failure in prune_failures {
			summary.push_str(&format!("\n    - {failure}"));
		}
	}
	summary
}
