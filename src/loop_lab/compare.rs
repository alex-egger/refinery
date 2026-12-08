//! Pure baseline comparator for Loop Lab runs.
//!
//! The comparator never executes code. It rejects structurally incomparable reports outright
//! (`Err`) and returns a [`LabComparison`] with `passed = false` for benchmark regressions,
//! candidate scope violations, or a failed cost gate. Latency, token, and retry figures are
//! reported as observations only and never decide the gate.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::model::{
	LAB_SCHEMA_VERSION, LabRunReport, TrialRecord, honest_cost_per_verified, validate_report,
};

/// Comparison schema version, emitted for stable downstream JSON consumers.
pub(crate) const COMPARISON_SCHEMA_VERSION: u32 = 1;

/// Tolerance for comparing floating-point verified rates (rates are ratios of small integers).
const RATE_EPSILON: f64 = 1e-12;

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
	pub cases: Vec<LabCaseComparison>,
	pub new_regressions: Vec<String>,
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
) -> Result<(), String> {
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
				));
			}
		}
	}
	Ok(())
}

/// The same case/repetition must be rooted at the same fixture in both reports.
fn check_cross_fixture_identity(
	baseline: &BTreeMap<&str, Vec<&TrialRecord>>,
	candidate: &BTreeMap<&str, Vec<&TrialRecord>>,
) -> Result<(), String> {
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
				));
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
	max_cost_increase_percent: Option<f64>,
) -> Result<LabComparison, String> {
	validate_report(baseline).map_err(|error| format!("invalid baseline report: {error}"))?;
	validate_report(candidate)
		.map_err(|error| format!("invalid candidate report: {error}"))?;
	if baseline.schema_version != LAB_SCHEMA_VERSION
		|| candidate.schema_version != LAB_SCHEMA_VERSION
	{
		return Err(format!(
			"both reports must use schema_version {LAB_SCHEMA_VERSION}"
		));
	}
	if !baseline.complete || !candidate.complete {
		return Err("both reports must be complete before comparison".to_string());
	}
	if !baseline.host_unchanged || !candidate.host_unchanged {
		return Err("both reports require host_unchanged=true".to_string());
	}
	if baseline.suite_fingerprint != candidate.suite_fingerprint {
		return Err(format!(
			"suite fingerprint mismatch: baseline `{}` != candidate `{}`",
			baseline.suite_fingerprint, candidate.suite_fingerprint
		));
	}
	if baseline.suite_name != candidate.suite_name {
		return Err(format!(
			"suite name mismatch: baseline `{}` != candidate `{}`",
			baseline.suite_name, candidate.suite_name
		));
	}
	if baseline.executor != candidate.executor {
		return Err(format!(
			"executor mismatch: baseline `{}` != candidate `{}`",
			baseline.executor, candidate.executor
		));
	}
	if baseline.repetitions != candidate.repetitions {
		return Err(format!(
			"repetitions mismatch: baseline {} != candidate {}",
			baseline.repetitions, candidate.repetitions
		));
	}
	if let Some(limit) = max_cost_increase_percent
		&& (!limit.is_finite() || limit < 0.0)
	{
		return Err("max_cost_increase_percent must be finite and nonnegative".to_string());
	}

	let baseline_cases = group_by_case(baseline);
	let candidate_cases = group_by_case(candidate);
	let baseline_keys = baseline_cases.keys().copied().collect::<BTreeSet<_>>();
	let candidate_keys = candidate_cases.keys().copied().collect::<BTreeSet<_>>();
	if baseline_keys != candidate_keys {
		return Err(format!(
			"case coverage mismatch: baseline [{:?}] != candidate [{:?}]",
			baseline_keys.iter().copied().collect::<Vec<_>>(),
			candidate_keys.iter().copied().collect::<Vec<_>>()
		));
	}
	for case_id in &baseline_keys {
		let baseline_count = baseline_cases.get(case_id).map(Vec::len).unwrap_or(0);
		let candidate_count = candidate_cases.get(case_id).map(Vec::len).unwrap_or(0);
		if baseline_count != candidate_count {
			return Err(format!(
				"case `{case_id}` trial count mismatch: baseline {baseline_count} != candidate {candidate_count}"
			));
		}
	}
	for case_id in &baseline_keys {
		let baseline_repetitions = baseline_cases
			.get(case_id)
			.map(|trials| {
				trials
					.iter()
					.map(|trial| trial.repetition)
					.collect::<BTreeSet<_>>()
			})
			.unwrap_or_default();
		let candidate_repetitions = candidate_cases
			.get(case_id)
			.map(|trials| {
				trials
					.iter()
					.map(|trial| trial.repetition)
					.collect::<BTreeSet<_>>()
			})
			.unwrap_or_default();
		if baseline_repetitions != candidate_repetitions {
			return Err(format!(
				"case `{case_id}` repetition coverage mismatch: baseline {baseline_repetitions:?} != candidate {candidate_repetitions:?}"
			));
		}
	}
	check_internal_fixture_identity("baseline", &baseline_cases)?;
	check_internal_fixture_identity("candidate", &candidate_cases)?;
	check_cross_fixture_identity(&baseline_cases, &candidate_cases)?;

	let mut failures = Vec::new();
	let mut diagnostics = Vec::new();

	let baseline_harness_version = baseline.harness_version.clone();
	let candidate_harness_version = candidate.harness_version.clone();
	if baseline_harness_version != candidate_harness_version {
		diagnostics.push(format!(
			"build identity differs: harness_version baseline `{baseline_harness_version}` != candidate `{candidate_harness_version}`"
		));
	}
	let build_identity_matches = [
		note_build_identity(
			"build_source_fingerprint",
			baseline.build_source_fingerprint.as_ref(),
			candidate.build_source_fingerprint.as_ref(),
			&mut diagnostics,
		),
		note_build_identity(
			"build_git_commit",
			baseline.build_git_commit.as_ref(),
			candidate.build_git_commit.as_ref(),
			&mut diagnostics,
		),
	]
	.into_iter()
	.all(|matched| matched)
		&& baseline_harness_version == candidate_harness_version;

	let mut cases = Vec::with_capacity(baseline_keys.len());
	let mut new_regressions = Vec::new();
	for case_id in &baseline_keys {
		let baseline_trials = &baseline_cases[case_id];
		let candidate_trials = &candidate_cases[case_id];
		let baseline_verified = baseline_trials
			.iter()
			.filter(|trial| trial.verified)
			.count();
		let candidate_verified = candidate_trials
			.iter()
			.filter(|trial| trial.verified)
			.count();
		let baseline_rate = verified_rate(baseline_verified, baseline_trials.len());
		let candidate_rate = verified_rate(candidate_verified, candidate_trials.len());
		let regression = candidate_rate + RATE_EPSILON < baseline_rate;
		if regression {
			new_regressions.push((*case_id).to_string());
			failures.push(format!(
				"new regression in case `{case_id}`: verified rate {baseline_rate:.3} -> {candidate_rate:.3}"
			));
		}
		cases.push(LabCaseComparison {
			case_id: (*case_id).to_string(),
			baseline_trials: baseline_trials.len(),
			candidate_trials: candidate_trials.len(),
			baseline_verified,
			candidate_verified,
			baseline_verified_rate: baseline_rate,
			candidate_verified_rate: candidate_rate,
			verified_rate_delta: candidate_rate - baseline_rate,
			baseline_scope_violations: scope_violations(baseline_trials.iter().copied()),
			candidate_scope_violations: scope_violations(candidate_trials.iter().copied()),
			regression,
		});
	}
	new_regressions.sort();
	new_regressions.dedup();

	// Scope is recomputed from trials, not trusted from the candidate summary.
	let baseline_scope_violations = scope_violations(&baseline.trials);
	let candidate_scope_violations = scope_violations(&candidate.trials);
	if candidate_scope_violations > 0 {
		failures.push(format!(
			"candidate has {candidate_scope_violations} trial(s) outside fixture scope"
		));
	}

	let baseline_cost_per_verified = honest_cost_per_verified(&baseline.trials);
	let candidate_cost_per_verified = honest_cost_per_verified(&candidate.trials);
	let mut cost_delta_percent = None;
	if let Some(baseline_cost) = baseline_cost_per_verified
		&& let Some(candidate_cost) = candidate_cost_per_verified
		&& baseline_cost > 0.0
	{
		cost_delta_percent = Some((candidate_cost - baseline_cost) / baseline_cost * 100.0);
	}
	let cost_gate_status = match max_cost_increase_percent {
		None => "not_enforced".to_string(),
		Some(limit) => match (baseline_cost_per_verified, candidate_cost_per_verified) {
			(Some(baseline_cost), Some(candidate_cost)) => {
				let ceiling = baseline_cost * (1.0 + limit / 100.0);
				if candidate_cost > ceiling {
					failures.push(format!(
						"cost per verified patch {candidate_cost:.6} exceeds baseline {baseline_cost:.6} by more than {limit}%"
					));
					"failed".to_string()
				} else {
					"passed".to_string()
				}
			}
			_ => {
				failures.push(
					"cost gate fail-closed: baseline or candidate lacks provider-reported cost for every completed trial"
						.to_string(),
				);
				"unavailable".to_string()
			}
		},
	};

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
		baseline_harness_version,
		candidate_harness_version,
		baseline_build_source_fingerprint: baseline.build_source_fingerprint.clone(),
		candidate_build_source_fingerprint: candidate.build_source_fingerprint.clone(),
		baseline_build_git_commit: baseline.build_git_commit.clone(),
		candidate_build_git_commit: candidate.build_git_commit.clone(),
		build_identity_matches,
		baseline_trials: baseline.trials.len(),
		candidate_trials: candidate.trials.len(),
		baseline_verified_trials: baseline.summary.verified_trials,
		candidate_verified_trials: candidate.summary.verified_trials,
		baseline_verified_rate,
		candidate_verified_rate,
		verified_rate_delta: candidate_verified_rate - baseline_verified_rate,
		cases,
		new_regressions,
		baseline_scope_violations,
		candidate_scope_violations,
		baseline_cost_per_verified,
		candidate_cost_per_verified,
		cost_delta_percent,
		max_cost_increase_percent,
		cost_gate_status,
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
