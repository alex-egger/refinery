//! Speculative batch merge and halving failure bisection inside the Refinery worktree.

use std::path::PathBuf;

use crate::worktree::{RepoLayout, head_commit_sha, prepare_refinery_worktree};

use super::{
	git::{commit_auto_fmt_changes, try_git_merge_branch},
	types::{RefineryCandidate, VerifyFn},
};
use refinery_base::Error;

/// Speculatively merge `candidates` on top of `base_sha`, partitioning into halves if verification fails.
pub(super) async fn integrate_and_bisect(
	layout: &RepoLayout,
	base_sha: &str,
	candidates: &[RefineryCandidate],
	verifier: &VerifyFn,
	refinery_crate_root: &mut Option<PathBuf>,
) -> Result<(String, Vec<RefineryCandidate>, Vec<(String, String)>), Error> {
	if candidates.is_empty() {
		return Ok((base_sha.to_string(), Vec::new(), Vec::new()));
	}

	let (refinery_git_root, crate_root) = prepare_refinery_worktree(layout, base_sha)?;
	// Acceptance filters must always target this dedicated worktree, never the host crate.
	*refinery_crate_root = Some(crate_root.clone());

	// Step 1: Attempt Git merge of all candidates onto `base_sha`, skipping immediate Git-level conflicts.
	let mut cleanly_merged: Vec<RefineryCandidate> = Vec::with_capacity(candidates.len());
	let mut failed: Vec<(String, String)> = Vec::new();

	for cand in candidates {
		match try_git_merge_branch(&refinery_git_root, &cand.branch) {
			Ok(()) => cleanly_merged.push(cand.clone()),
			Err(conflict_msg) => failed.push((cand.branch.clone(), conflict_msg.to_string())),
		}
	}

	if cleanly_merged.is_empty() {
		return Ok((base_sha.to_string(), Vec::new(), failed));
	}

	// If `cargo fmt` inside verification reformats files, commit the formatting adjustment cleanly.
	// Always run the full suite first; per-task acceptance filters run afterward.

	match verifier(&crate_root, None).await {
		Ok(()) => {
			// Commit any auto-fmt tweaks produced during verification.
			commit_auto_fmt_changes(&refinery_git_root)?;
			let new_head = head_commit_sha(&refinery_git_root)?;
			Ok((new_head, cleanly_merged, failed))
		}
		Err(diag) => {
			if cleanly_merged.len() == 1 {
				failed.push((cleanly_merged[0].branch.clone(), diag.to_string()));
				return Ok((base_sha.to_string(), Vec::new(), failed));
			}

			// Halving bisection: split `cleanly_merged` into two halves, advance `base_sha` with
			// everything that passes on the left, then test the right half on top of that!
			let mid = cleanly_merged.len() / 2;
			let (left, right) = cleanly_merged.split_at(mid);

			let (mid_sha, mut good_left, fail_left) = Box::pin(integrate_and_bisect(
				layout,
				base_sha,
				left,
				verifier,
				refinery_crate_root,
			))
			.await?;
			failed.extend(fail_left);

			let (final_sha, good_right, fail_right) = Box::pin(integrate_and_bisect(
				layout,
				&mid_sha,
				right,
				verifier,
				refinery_crate_root,
			))
			.await?;
			good_left.extend(good_right);
			failed.extend(fail_right);

			Ok((final_sha, good_left, failed))
		}
	}
}
