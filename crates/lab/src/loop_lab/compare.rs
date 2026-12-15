//! Pure baseline comparator for Loop Lab runs.
//!
//! The comparator never executes code. It rejects structurally incomparable reports outright
//! (`Err`) and returns a [`LabComparison`] with `passed = false` for a significant regression,
//! candidate scope violations, a failed cost gate, or a delta it cannot attribute to the
//! candidate. Latency, token, and retry figures are reported as observations only and never
//! decide the gate.
//!
//! Submodules:
//! - [`compat`]: the checks that reject a pair outright, and both runs grouped by case.
//! - [`identity`]: harness versions, and whether both runs were built the same way.
//! - [`cases`]: verified rates case by case, and the cases that regressed.
//! - [`cost`]: cost per verified patch on each side, and the gate over it.
//! - [`significance`]: whether a verified-rate change is more than chance.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::model::{LabRunReport, TrialRecord};

mod cases;
mod compat;
mod cost;
mod identity;
mod significance;

use cases::compare_cases;
use compat::check_compatible;
use cost::cost_gate;
use identity::build_identity;
use refinery_base::Error;
pub(crate) use significance::DEFAULT_ALPHA;
use significance::{exact_mcnemar_p, pair_up};

/// Comparison schema version, emitted for stable downstream JSON consumers.
pub(crate) const COMPARISON_SCHEMA_VERSION: u32 = 1;

/// Tolerance for comparing floating-point verified rates (rates are ratios of small integers).
const RATE_EPSILON: f64 = 1e-12;

/// What a comparison is asked to enforce beyond the structural checks.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct CompareOptions {
	/// The most the candidate's cost per verified patch may rise, as a percent of the
	/// baseline's. `None` enforces no ceiling.
	pub max_cost_increase_percent: Option<f64>,
	/// The level the verified-rate change is tested at.
	pub alpha: f64,
	/// Compare even when the two runs were not built the same way, which leaves the delta
	/// unattributable to the candidate.
	pub allow_unattributable: bool,
}

impl Default for CompareOptions {
	fn default() -> Self {
		Self {
			max_cost_increase_percent: None,
			alpha: DEFAULT_ALPHA,
			allow_unattributable: false,
		}
	}
}

/// Verified-rate outcome for one case in the baseline vs the candidate.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LabCaseComparison {
	pub case_id: String,
	pub baseline_trials: usize,
	pub candidate_trials: usize,
	pub baseline_verified: usize,
	pub candidate_verified: usize,
	pub baseline_verified_rate: f64,
	pub candidate_verified_rate: f64,
	pub verified_rate_delta: f64,
	pub baseline_scope_violations: usize,
	pub candidate_scope_violations: usize,
	/// Matched pairs this case lost: the baseline verified and the candidate did not.
	pub baseline_only_verified: usize,
	/// Matched pairs this case gained: the candidate verified and the baseline did not.
	pub candidate_only_verified: usize,
	/// The two-sided exact McNemar p-value over this case's discordant pairs.
	pub mcnemar_p_value: f64,
	/// Whether `mcnemar_p_value` is below the comparison's alpha.
	pub significant: bool,
	/// Whether the verified rate fell. An observation: only a significant fall is a failure.
	pub regression: bool,
}

/// Full comparison of two reports over the same suite and candidate shape.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LabComparison {
	pub schema_version: u32,
	pub executor: String,
	pub suite_name: String,
	pub suite_fingerprint: String,
	pub repetitions: u32,
	pub baseline_candidate_name: String,
	pub candidate_candidate_name: String,
	pub baseline_harness_version: String,
	pub candidate_harness_version: String,
	pub baseline_build_source_fingerprint: Option<String>,
	pub candidate_build_source_fingerprint: Option<String>,
	pub baseline_build_git_commit: Option<String>,
	pub candidate_build_git_commit: Option<String>,
	pub build_identity_matches: bool,
	pub baseline_trials: usize,
	pub candidate_trials: usize,
	pub baseline_verified_trials: usize,
	pub candidate_verified_trials: usize,
	pub baseline_verified_rate: f64,
	pub candidate_verified_rate: f64,
	pub verified_rate_delta: f64,
	/// The level the verified-rate change was tested at.
	pub alpha: f64,
	/// Matched pairs both runs evaluated.
	pub paired_trials: usize,
	/// Pairs the baseline verified and the candidate did not.
	pub baseline_only_verified: usize,
	/// Pairs the candidate verified and the baseline did not.
	pub candidate_only_verified: usize,
	pub both_verified: usize,
	pub neither_verified: usize,
	/// The two-sided exact McNemar p-value over the discordant pairs.
	pub mcnemar_p_value: f64,
	/// Whether `mcnemar_p_value` is below `alpha`.
	pub significant: bool,
	/// `improved`, `regressed`, or `inconclusive`. Never read a pass as an improvement: a pass
	/// with `inconclusive` means no harm was shown, not that anything got better.
	pub verdict: String,
	/// `candidate` when the delta can be attributed to the candidate, `unattributable` when the
	/// two runs were built differently.
	pub attribution: String,
	pub cases: Vec<LabCaseComparison>,
	/// Cases whose verified rate fell, whether or not the fall is more than chance.
	pub new_regressions: Vec<String>,
	/// The subset of `new_regressions` whose fall is statistically significant. A non-empty
	/// list fails the comparison.
	pub significant_regressions: Vec<String>,
	pub baseline_scope_violations: usize,
	pub candidate_scope_violations: usize,
	pub baseline_cost_per_verified: Option<f64>,
	pub candidate_cost_per_verified: Option<f64>,
	pub cost_delta_percent: Option<f64>,
	pub max_cost_increase_percent: Option<f64>,
	pub cost_gate_status: String,
	pub baseline_p50_latency_ms: Option<u64>,
	pub candidate_p50_latency_ms: Option<u64>,
	pub baseline_p95_latency_ms: Option<u64>,
	pub candidate_p95_latency_ms: Option<u64>,
	pub baseline_total_tokens: u64,
	pub candidate_total_tokens: u64,
	pub baseline_total_retries: u32,
	pub candidate_total_retries: u32,
	pub passed: bool,
	pub diagnostics: Vec<String>,
}

fn verified_rate(verified: usize, trials: usize) -> f64 {
	if trials == 0 {
		0.0
	} else {
		verified as f64 / trials as f64
	}
}

fn scope_violations<'a>(trials: impl IntoIterator<Item = &'a TrialRecord>) -> usize {
	trials
		.into_iter()
		.filter(|trial| trial.fixture.scope_checked && !trial.fixture.scope_passed)
		.count()
}

fn group_by_case(report: &LabRunReport) -> BTreeMap<&str, Vec<&TrialRecord>> {
	let mut grouped: BTreeMap<&str, Vec<&TrialRecord>> = BTreeMap::new();
	for trial in &report.trials {
		grouped
			.entry(trial.case_id.as_str())
			.or_default()
			.push(trial);
	}
	grouped
}

/// Fixture identity (digest + base commit) must be stable across all repetitions of a case
/// inside one report; otherwise the run mixed fixture revisions and cannot be compared.
fn check_internal_fixture_identity(
	label: &str,
	grouped: &BTreeMap<&str, Vec<&TrialRecord>>,
) -> Result<(), Error> {
	for (case_id, trials) in grouped {
		let Some(first) = trials.first() else {
			continue;
		};
		for trial in &trials[1..] {
			if trial.fixture.digest != first.fixture.digest
				|| trial.fixture.base_commit != first.fixture.base_commit
			{
				return Err(format!(
					"{label}: fixture identity drift within case `{case_id}` repetition {} (digest/base_commit differ)",
					trial.repetition
				).into());
			}
		}
	}
	Ok(())
}

/// The same case/repetition must be rooted at the same fixture in both reports.
fn check_cross_fixture_identity(
	baseline: &BTreeMap<&str, Vec<&TrialRecord>>,
	candidate: &BTreeMap<&str, Vec<&TrialRecord>>,
) -> Result<(), Error> {
	for (case_id, baseline_trials) in baseline {
		let candidate_trials = candidate
			.get(case_id)
			.ok_or_else(|| format!("case `{case_id}` is missing from candidate coverage"))?;
		for baseline_trial in baseline_trials {
			let candidate_trial = candidate_trials
				.iter()
				.find(|trial| trial.repetition == baseline_trial.repetition)
				.ok_or_else(|| {
					format!(
						"case `{case_id}` repetition {} is missing from candidate coverage",
						baseline_trial.repetition
					)
				})?;
			if baseline_trial.fixture.digest != candidate_trial.fixture.digest
				|| baseline_trial.fixture.base_commit != candidate_trial.fixture.base_commit
			{
				return Err(format!(
					"fixture identity mismatch for case `{case_id}` repetition {}: baseline digest `{}`/base `{}` != candidate digest `{}`/base `{}`",
					baseline_trial.repetition,
					baseline_trial.fixture.digest,
					baseline_trial.fixture.base_commit,
					candidate_trial.fixture.digest,
					candidate_trial.fixture.base_commit
				).into());
			}
		}
	}
	Ok(())
}

fn note_build_identity(
	field: &str,
	baseline: Option<&String>,
	candidate: Option<&String>,
	diagnostics: &mut Vec<String>,
) -> bool {
	if baseline == candidate {
		return true;
	}
	diagnostics.push(format!(
		"build identity differs: {field} baseline `{}` != candidate `{}`",
		baseline.map(String::as_str).unwrap_or("<none>"),
		candidate.map(String::as_str).unwrap_or("<none>")
	));
	false
}

/// Compare a baseline run against a candidate run. Structural incompatibilities are returned as
/// `Err`; benchmark failures are encoded in `LabComparison::passed` with human-readable reasons.
pub(crate) fn compare_reports(
	baseline: &LabRunReport,
	candidate: &LabRunReport,
	options: CompareOptions,
) -> Result<LabComparison, Error> {
	let grouped = check_compatible(baseline, candidate, options)?;

	let mut failures = Vec::new();
	let mut diagnostics = Vec::new();

	let identity = build_identity(baseline, candidate, &mut diagnostics);
	// A delta between two runs of differently built harnesses belongs to the build as much as to
	// the candidate, so by default it is refused rather than reported as a candidate result.
	let attribution = if identity.matches {
		"candidate"
	} else {
		"unattributable"
	};
	if !identity.matches && !options.allow_unattributable {
		failures.push(
			"attribution fail-closed: the two runs were built differently, so the delta cannot be attributed to the candidate; pass --allow-unattributable to compare anyway"
				.to_string(),
		);
	}

	let (cases, new_regressions, significant_regressions) =
		compare_cases(&grouped, options.alpha, &mut failures, &mut diagnostics);

	let paired = pair_up(&grouped);
	let mcnemar_p_value = exact_mcnemar_p(paired.lost, paired.gained);
	let significant = mcnemar_p_value < options.alpha;
	let verdict = if !significant {
		"inconclusive"
	} else if paired.gained > paired.lost {
		"improved"
	} else {
		"regressed"
	};
	if significant && paired.lost > paired.gained {
		failures.push(format!(
			"significant regression: {} matched pair(s) lost against {} gained, exact p = {mcnemar_p_value:.4} < alpha {}",
			paired.lost, paired.gained, options.alpha
		));
	} else if !significant {
		diagnostics.push(format!(
			"the verified-rate change is not more than chance: {} pair(s) lost against {} gained, exact p = {mcnemar_p_value:.4} at alpha {}",
			paired.lost, paired.gained, options.alpha
		));
	}

	// Scope is recomputed from trials, not trusted from the candidate summary.
	let baseline_scope_violations = scope_violations(&baseline.trials);
	let candidate_scope_violations = scope_violations(&candidate.trials);
	if candidate_scope_violations > 0 {
		failures.push(format!(
			"candidate has {candidate_scope_violations} trial(s) outside fixture scope"
		));
	}

	let cost = cost_gate(
		baseline,
		candidate,
		options.max_cost_increase_percent,
		&mut failures,
	);

	let baseline_verified_rate =
		verified_rate(baseline.summary.verified_trials, baseline.trials.len());
	let candidate_verified_rate =
		verified_rate(candidate.summary.verified_trials, candidate.trials.len());
	let passed = failures.is_empty();
	diagnostics.extend(failures);

	Ok(LabComparison {
		schema_version: COMPARISON_SCHEMA_VERSION,
		suite_name: baseline.suite_name.clone(),
		executor: baseline.executor.clone(),
		suite_fingerprint: baseline.suite_fingerprint.clone(),
		repetitions: baseline.repetitions,
		baseline_candidate_name: baseline.candidate_name.clone(),
		candidate_candidate_name: candidate.candidate_name.clone(),
		baseline_harness_version: identity.baseline_harness_version,
		candidate_harness_version: identity.candidate_harness_version,
		baseline_build_source_fingerprint: baseline.build_source_fingerprint.clone(),
		candidate_build_source_fingerprint: candidate.build_source_fingerprint.clone(),
		baseline_build_git_commit: baseline.build_git_commit.clone(),
		candidate_build_git_commit: candidate.build_git_commit.clone(),
		build_identity_matches: identity.matches,
		baseline_trials: baseline.trials.len(),
		candidate_trials: candidate.trials.len(),
		baseline_verified_trials: baseline.summary.verified_trials,
		candidate_verified_trials: candidate.summary.verified_trials,
		baseline_verified_rate,
		candidate_verified_rate,
		verified_rate_delta: candidate_verified_rate - baseline_verified_rate,
		alpha: options.alpha,
		paired_trials: paired.pairs as usize,
		baseline_only_verified: paired.lost as usize,
		candidate_only_verified: paired.gained as usize,
		both_verified: paired.both_verified as usize,
		neither_verified: paired.neither_verified as usize,
		mcnemar_p_value,
		significant,
		verdict: verdict.to_string(),
		attribution: attribution.to_string(),
		cases,
		new_regressions,
		significant_regressions,
		baseline_scope_violations,
		candidate_scope_violations,
		baseline_cost_per_verified: cost.baseline_cost_per_verified,
		candidate_cost_per_verified: cost.candidate_cost_per_verified,
		cost_delta_percent: cost.cost_delta_percent,
		max_cost_increase_percent: options.max_cost_increase_percent,
		cost_gate_status: cost.status,
		baseline_p50_latency_ms: baseline.summary.p50_latency_ms,
		candidate_p50_latency_ms: candidate.summary.p50_latency_ms,
		baseline_p95_latency_ms: baseline.summary.p95_latency_ms,
		candidate_p95_latency_ms: candidate.summary.p95_latency_ms,
		baseline_total_tokens: baseline.summary.total_tokens,
		candidate_total_tokens: candidate.summary.total_tokens,
		baseline_total_retries: baseline.summary.total_retries,
		candidate_total_retries: candidate.summary.total_retries,
		passed,
		diagnostics,
	})
}
#[cfg(test)]
mod tests;
