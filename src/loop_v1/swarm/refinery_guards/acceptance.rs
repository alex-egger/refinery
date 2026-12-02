//! Per-task acceptance filters, enforced only after the mandatory full-suite pass.

use std::path::Path;

use crate::loop_v1::swarm::refinery::{RefineryCandidate, RefineryOutcome, VerifyFn};

/// Run every per-task acceptance filter after the mandatory full-suite pass.
/// A failure returns an unlanded outcome; callers must not fast-forward the host.
pub(in crate::loop_v1::swarm) async fn acceptance_gate(
	candidates: &[RefineryCandidate],
	refinery_crate_root: &Path,
	verifier: &VerifyFn,
	failed_branches: &mut Vec<(String, String)>,
	verified_sha: String,
) -> Option<RefineryOutcome> {
	for candidate in candidates {
		let Some(filter) = candidate.acceptance_filter.as_deref().map(str::trim) else {
			continue;
		};
		if filter.is_empty() {
			continue;
		}
		if let Err(error) = verifier(refinery_crate_root, Some(filter)).await {
			failed_branches.push((candidate.branch.clone(), error));
			return Some(RefineryOutcome {
				merged_branches: Vec::new(),
				merged_commit: None,
				failed_branches: failed_branches.clone(),
				fast_forwarded_host: false,
				summary: format!(
					"Refinery acceptance filter rejected `{}`; verified commit `{verified_sha}` was not fast-forwarded into the host.",
					candidate.branch
				),
			});
		}
	}
	None
}
