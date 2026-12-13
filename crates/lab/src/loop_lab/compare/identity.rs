//! Build identity: the harness versions of the two runs, and whether they were built from the
//! same source and commit. A difference is a diagnostic, never a failure.

use super::note_build_identity;
use crate::loop_lab::model::LabRunReport;

/// Both runs' harness versions, and whether every piece of build identity matched.
pub(super) struct BuildIdentity {
	pub(super) baseline_harness_version: String,
	pub(super) candidate_harness_version: String,
	pub(super) matches: bool,
}

/// Note every difference in build identity, in order, and report whether there were none. All
/// three pieces are compared even after one of them differs, so the diagnostics are complete.
pub(super) fn build_identity(
	baseline: &LabRunReport,
	candidate: &LabRunReport,
	diagnostics: &mut Vec<String>,
) -> BuildIdentity {
	let baseline_harness_version = baseline.harness_version.clone();
	let candidate_harness_version = candidate.harness_version.clone();
	if baseline_harness_version != candidate_harness_version {
		diagnostics.push(format!(
			"build identity differs: harness_version baseline `{baseline_harness_version}` != candidate `{candidate_harness_version}`"
		));
	}
	let matches = [
		note_build_identity(
			"build_source_fingerprint",
			baseline.build_source_fingerprint.as_ref(),
			candidate.build_source_fingerprint.as_ref(),
			diagnostics,
		),
		note_build_identity(
			"build_git_commit",
			baseline.build_git_commit.as_ref(),
			candidate.build_git_commit.as_ref(),
			diagnostics,
		),
	]
	.into_iter()
	.all(|matched| matched)
		&& baseline_harness_version == candidate_harness_version;
	BuildIdentity {
		baseline_harness_version,
		candidate_harness_version,
		matches,
	}
}
