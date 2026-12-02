//! Pure baseline comparator for Loop Lab runs.
//!
//! The comparator never executes code. It rejects structurally incomparable reports outright
//! (`Err`) and returns a [`LabComparison`] with `passed = false` for benchmark regressions,
//! candidate scope violations, or a failed cost gate. Latency, token, and retry figures are
//! reported as observations only and never decide the gate.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::model::{
	LAB_SCHEMA_VERSION, LabRunReport, MAX_RAW_INPUT_BYTES, TrialRecord,
	honest_cost_per_verified, validate_report,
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

/// Strict, bounded parse of a previously emitted comparison document.
#[allow(dead_code)]
pub(crate) fn parse_comparison_json(raw: &str) -> Result<LabComparison, String> {
	if raw.len() > MAX_RAW_INPUT_BYTES {
		return Err(format!(
			"input document exceeds the {MAX_RAW_INPUT_BYTES}-byte limit"
		));
	}
	let comparison: LabComparison = serde_json::from_str(raw)
		.map_err(|error| format!("invalid LabComparison JSON: {error}"))?;
	if comparison.schema_version != COMPARISON_SCHEMA_VERSION {
		return Err(format!(
			"unsupported LabComparison schema_version {}; expected {COMPARISON_SCHEMA_VERSION}",
			comparison.schema_version
		));
	}
	if !comparison.passed && comparison.diagnostics.is_empty() {
		return Err("failed comparison must record at least one diagnostic".to_string());
	}
	Ok(comparison)
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::loop_v1::loop_lab::model::{
		AcceptanceRecord, AgentTelemetry, CandidateConfig, FixtureEvidence, LabSuite,
		parse_candidate_config_toml, parse_lab_run_report_json, parse_lab_suite_toml,
		summarize,
	};

	fn suite() -> LabSuite {
		parse_lab_suite_toml(
			r#"
schema_version = 1
name = "loop-lab-test"
repetitions = 2
timeout_secs = 60
max_total_cost_usd = 2.0

[[cases]]
id = "add-one"
template = "fixtures/arithmetic"
goal = "Implement add_one."
allowed_paths = ["src/lib.rs"]
cargo_test_filter = "tests::adds_one"

[[cases]]
id = "normalize-title"
template = "fixtures/normalize-title"
goal = "Implement normalize_title."
allowed_paths = ["src/lib.rs"]
"#,
		)
		.expect("valid suite")
	}

	fn candidate() -> CandidateConfig {
		parse_candidate_config_toml(
			r#"
schema_version = 1
name = "candidate-a"
model = "cheap"
max_turns = 20
max_tokens = 40000
max_cost_usd = 0.2
prompt_suffix = "stay in scope"
"#,
		)
		.expect("valid candidate")
	}

	fn trial(
		case: &str,
		repetition: u32,
		verified: bool,
		reported: bool,
		cost: f64,
		duration_ms: u64,
		scope_ok: bool,
	) -> TrialRecord {
		TrialRecord {
			trial_id: format!("{case}-{repetition}"),
			case_id: case.to_string(),
			repetition,
			status: "completed".to_string(),
			verified,
			started_unix_ms: 1_700_000_000_000,
			duration_ms,
			fixture: FixtureEvidence {
				digest: "fixture-a".to_string(),
				base_commit: "base-one".to_string(),
				head_commit: Some("head-one".to_string()),
				workdir: "build/case".to_string(),
				changed_files: vec!["src/lib.rs".to_string()],
				off_scope_files: Vec::new(),
				scope_checked: true,
				scope_passed: scope_ok,
				diff_stat: Some("1 file changed".to_string()),
				patch_file: "build/patch.diff".to_string(),
			},
			acceptance: AcceptanceRecord {
				initial_passed: false,
				final_passed: verified,
				initial_exit_code: Some(101),
				final_exit_code: Some(if verified { 0 } else { 1 }),
				initial_log: "initial failed".to_string(),
				final_log: "final passed".to_string(),
			},
			agent: Some(AgentTelemetry {
				status: "completed".to_string(),
				model: "cheap".to_string(),
				output: String::new(),
				error: None,
				turns_used: 3,
				max_turns: 20,
				tokens_used: 100,
				prompt_tokens: Some(60),
				completion_tokens: Some(40),
				cached_tokens: 0,
				cost_usd: cost,
				cost_reported: reported,
				retries: 0,
				budget_exhausted: None,
				structured_status: Some("complete".to_string()),
				stop_reason: Some("stop".to_string()),
				elapsed_ms: duration_ms,
			}),
			failure_reasons: Vec::new(),
			agent_stdout_log: String::new(),
			command: "[\"cargo\",\"test\",\"--\",\"tests::case\"]".to_string(),
			agent_stderr_log: String::new(),
		}
	}

	fn four_trials(
		verified: [bool; 4],
		costs: [f64; 4],
		reported: [bool; 4],
	) -> Vec<TrialRecord> {
		let cases = ["add-one", "add-one", "normalize-title", "normalize-title"];
		let durations = [10_u64, 20, 30, 100];
		(0..4)
			.map(|index| {
				trial(
					cases[index],
					index as u32 % 2 + 1,
					verified[index],
					reported[index],
					costs[index],
					durations[index],
					true,
				)
			})
			.collect()
	}

	fn report(
		suite: &LabSuite,
		candidate: &CandidateConfig,
		trials: Vec<TrialRecord>,
	) -> LabRunReport {
		let summary = summarize(suite, &trials);
		LabRunReport {
			schema_version: LAB_SCHEMA_VERSION,
			suite_name: suite.name.clone(),
			suite_fingerprint: suite.fingerprint().expect("fingerprint"),
			candidate_name: candidate.name.clone(),
			candidate_fingerprint: candidate.fingerprint().expect("fingerprint"),
			candidate: candidate.clone(),
			repetitions: suite.repetitions,
			executor: "agent_subprocess_v1".to_string(),
			harness_version: "test-harness".to_string(),
			build_source_fingerprint: Some("build-a".to_string()),
			build_git_commit: Some("deadbeef".to_string()),
			host_unchanged: true,
			complete: true,
			trials,
			summary,
		}
	}

	#[test]
	fn summarize_repeated_trials_and_cost_honesty() {
		let suite = suite();
		let mut trials = four_trials(
			[true, false, true, false],
			[0.1, 0.2, 0.3, 0.4],
			[true, false, true, true],
		);
		let summary = summarize(&suite, &trials);
		assert_eq!(summary.planned_trials, 4);
		assert_eq!(summary.completed_trials, 4);
		assert_eq!(summary.verified_trials, 2);
		assert!((summary.total_cost_usd - 1.0).abs() < 1e-9);
		assert_eq!(summary.cost_reported_trials, 3);
		assert_eq!(summary.cost_per_verified_patch, None);
		assert_eq!(summary.p50_latency_ms, Some(20));
		assert_eq!(summary.p95_latency_ms, Some(100));
		assert_eq!(summary.total_tokens, 400);
		assert_eq!(summary.token_reported_trials, 4);
		assert_eq!(summary.total_turns, 12);

		for trial in &mut trials {
			trial.agent.as_mut().expect("agent").cost_reported = true;
		}
		let summary = summarize(&suite, &trials);
		assert_eq!(summary.cost_reported_trials, 4);
		assert!(
			summary
				.cost_per_verified_patch
				.is_some_and(|cost| (cost - 0.5).abs() < 1e-9)
		);
	}

	#[test]
	fn compare_equal_runs_passes() {
		let suite = suite();
		let candidate = candidate();
		let baseline = report(
			&suite,
			&candidate,
			four_trials([true, true, true, true], [0.1; 4], [true; 4]),
		);
		let candidate_report = report(
			&suite,
			&candidate,
			four_trials([true, true, true, true], [0.1; 4], [true; 4]),
		);
		let comparison =
			compare_reports(&baseline, &candidate_report, Some(0.0)).expect("comparable");
		assert!(comparison.passed, "{:?}", comparison.diagnostics);
		assert!(comparison.new_regressions.is_empty());
		assert_eq!(comparison.cost_gate_status, "passed");
		assert!(
			comparison
				.baseline_cost_per_verified
				.is_some_and(|cost| (cost - 0.1).abs() < 1e-9)
		);
		assert!(
			comparison
				.candidate_cost_per_verified
				.is_some_and(|cost| (cost - 0.1).abs() < 1e-9)
		);
		assert_eq!(comparison.cases.len(), 2);
		assert!(comparison.cases.iter().all(|case| !case.regression));
	}

	#[test]
	fn compare_improvement_passes_and_reports_delta() {
		let suite = suite();
		let candidate = candidate();
		let baseline = report(
			&suite,
			&candidate,
			four_trials([true, false, true, false], [0.1; 4], [true; 4]),
		);
		let candidate_report = report(
			&suite,
			&candidate,
			four_trials([true, true, true, true], [0.1; 4], [true; 4]),
		);
		let comparison =
			compare_reports(&baseline, &candidate_report, None).expect("comparable");
		assert!(comparison.passed, "{:?}", comparison.diagnostics);
		assert!(comparison.verified_rate_delta > 0.0);
		assert_eq!(comparison.cost_gate_status, "not_enforced");
		assert!(
			comparison
				.cases
				.iter()
				.all(|case| case.verified_rate_delta > 0.0)
		);
	}

	#[test]
	fn compare_regression_fails_with_case_id() {
		let suite = suite();
		let candidate = candidate();
		let baseline = report(
			&suite,
			&candidate,
			four_trials([true, true, true, true], [0.1; 4], [true; 4]),
		);
		let mut candidate_trials = four_trials([true, true, true, true], [0.1; 4], [true; 4]);
		candidate_trials[1].verified = false;
		candidate_trials[1].acceptance.final_passed = false;
		candidate_trials[1].acceptance.final_exit_code = Some(1);
		let candidate_report = report(&suite, &candidate, candidate_trials);
		let comparison =
			compare_reports(&baseline, &candidate_report, None).expect("comparable");
		assert!(!comparison.passed);
		assert_eq!(comparison.new_regressions, vec!["add-one".to_string()]);
		assert!(comparison.cases.iter().any(|case| case.regression));
	}

	#[test]
	fn compare_scope_violation_fails_independently_of_summary() {
		let suite = suite();
		let candidate = candidate();
		let baseline = report(
			&suite,
			&candidate,
			four_trials([true; 4], [0.1; 4], [true; 4]),
		);
		let mut trials = four_trials([true; 4], [0.1; 4], [true; 4]);
		trials[2].fixture.scope_passed = false;
		trials[2].verified = false;
		trials[2].acceptance.final_passed = false;
		trials[2].acceptance.final_exit_code = Some(1);
		let candidate_report = report(&suite, &candidate, trials);
		assert_eq!(candidate_report.summary.scope_violations, 1);
		let comparison =
			compare_reports(&baseline, &candidate_report, None).expect("comparable");
		assert!(!comparison.passed);
		assert_eq!(comparison.candidate_scope_violations, 1);
		assert!(
			comparison
				.diagnostics
				.iter()
				.any(|line| line.contains("outside fixture scope"))
		);
	}

	#[test]
	fn compare_rejects_incomplete_and_mismatched_reports() {
		let suite = suite();
		let candidate = candidate();
		let baseline = report(
			&suite,
			&candidate,
			four_trials([true; 4], [0.1; 4], [true; 4]),
		);
		let candidate_report = report(
			&suite,
			&candidate,
			four_trials([true; 4], [0.1; 4], [true; 4]),
		);

		let mut incomplete = candidate_report.clone();
		incomplete.complete = false;
		assert!(compare_reports(&baseline, &incomplete, None).is_err());

		let mut host_changed = candidate_report.clone();
		host_changed.host_unchanged = false;
		assert!(compare_reports(&baseline, &host_changed, None).is_err());

		let mut wrong_suite = candidate_report.clone();
		wrong_suite.suite_fingerprint = "0000000000000000".to_string();
		assert!(compare_reports(&baseline, &wrong_suite, None).is_err());

		let mut wrong_name = candidate_report.clone();
		wrong_name.suite_name = "other-suite".to_string();
		assert!(compare_reports(&baseline, &wrong_name, None).is_err());

		let mut wrong_executor = candidate_report.clone();
		wrong_executor.executor = "fake_executor".to_string();
		let error = compare_reports(&baseline, &wrong_executor, None).unwrap_err();
		assert!(error.contains("executor mismatch"), "{error}");

		let mut wrong_repetitions = candidate_report.clone();
		wrong_repetitions.repetitions = 3;
		wrong_repetitions.summary.planned_trials = 6;
		assert!(compare_reports(&baseline, &wrong_repetitions, None).is_err());

		let mut missing_case = candidate_report.clone();
		missing_case
			.trials
			.retain(|trial| trial.case_id == "add-one");
		missing_case.summary = summarize(&suite, &missing_case.trials);
		assert!(compare_reports(&baseline, &missing_case, None).is_err());
	}

	#[test]
	fn compare_binds_fixture_identity_across_repetitions_and_reports() {
		let suite = suite();
		let candidate = candidate();
		let baseline = report(
			&suite,
			&candidate,
			four_trials([true; 4], [0.1; 4], [true; 4]),
		);
		let candidate_report = report(
			&suite,
			&candidate,
			four_trials([true; 4], [0.1; 4], [true; 4]),
		);

		let mut cross_drift = candidate_report.clone();
		cross_drift.trials[0].fixture.digest = "fixture-b".to_string();
		cross_drift.trials[1].fixture.digest = "fixture-b".to_string();
		let error = compare_reports(&baseline, &cross_drift, None).unwrap_err();
		assert!(error.contains("fixture identity mismatch"), "{error}");

		let mut internal_drift = candidate_report.clone();
		internal_drift.trials[1].fixture.base_commit = "base-two".to_string();
		let error = compare_reports(&baseline, &internal_drift, None).unwrap_err();
		assert!(error.contains("fixture identity drift"), "{error}");
	}

	#[test]
	fn compare_cost_gate_fail_closed_without_reported_cost() {
		let suite = suite();
		let candidate = candidate();
		let baseline = report(
			&suite,
			&candidate,
			four_trials([true; 4], [0.1; 4], [true; 4]),
		);
		let candidate_report = report(
			&suite,
			&candidate,
			four_trials([true; 4], [0.1; 4], [true, true, true, false]),
		);
		assert_eq!(candidate_report.summary.cost_per_verified_patch, None);
		let enforced =
			compare_reports(&baseline, &candidate_report, Some(10.0)).expect("comparable");
		assert!(!enforced.passed);
		assert_eq!(enforced.cost_gate_status, "unavailable");
		assert!(
			enforced
				.diagnostics
				.iter()
				.any(|line| line.contains("fail-closed"))
		);

		let unenforced =
			compare_reports(&baseline, &candidate_report, None).expect("comparable");
		assert!(unenforced.passed);
		assert_eq!(unenforced.cost_gate_status, "not_enforced");
	}

	#[test]
	fn compare_cost_gate_enforces_limit_including_failed_attempts() {
		let suite = suite();
		let candidate = candidate();
		let baseline = report(
			&suite,
			&candidate,
			four_trials([true, false, true, false], [0.1; 4], [true; 4]),
		);
		assert_eq!(baseline.summary.cost_per_verified_patch, Some(0.2));
		let within = report(
			&suite,
			&candidate,
			four_trials([true, false, true, false], [0.11; 4], [true; 4]),
		);
		assert_eq!(within.summary.cost_per_verified_patch, Some(0.22));
		let passed = compare_reports(&baseline, &within, Some(10.0)).expect("comparable");
		assert!(passed.passed, "{:?}", passed.diagnostics);
		assert_eq!(passed.cost_gate_status, "passed");
		assert!(
			passed
				.cost_delta_percent
				.is_some_and(|delta| (delta - 10.0).abs() < 1e-9)
		);

		let over = report(
			&suite,
			&candidate,
			four_trials([true, false, true, false], [0.2; 4], [true; 4]),
		);
		let failed = compare_reports(&baseline, &over, Some(10.0)).expect("comparable");
		assert!(!failed.passed);
		assert_eq!(failed.cost_gate_status, "failed");
	}

	#[test]
	fn compare_surfaces_build_identity_without_rejecting() {
		let suite = suite();
		let candidate = candidate();
		let baseline = report(
			&suite,
			&candidate,
			four_trials([true; 4], [0.1; 4], [true; 4]),
		);
		let mut different = report(
			&suite,
			&candidate,
			four_trials([true; 4], [0.1; 4], [true; 4]),
		);
		different.harness_version = "new-harness".to_string();
		different.build_git_commit = Some("cafebabe".to_string());
		let comparison = compare_reports(&baseline, &different, None).expect("comparable");
		assert!(comparison.passed);
		assert!(!comparison.build_identity_matches);
		assert_eq!(comparison.baseline_harness_version, "test-harness");
		assert_eq!(comparison.candidate_harness_version, "new-harness");
		assert!(
			comparison
				.diagnostics
				.iter()
				.any(|line| line.contains("harness_version"))
		);
	}

	#[test]
	fn validate_report_requires_verified_preconditions() {
		let suite = suite();
		let candidate = candidate();
		let mut trials = four_trials([true; 4], [0.1; 4], [true; 4]);
		trials[0].agent.as_mut().expect("agent").structured_status =
			Some("incomplete".to_string());
		let mut invalid = report(&suite, &candidate, trials);
		assert!(invalid.validate().is_err());

		invalid.trials[0]
			.agent
			.as_mut()
			.expect("agent")
			.structured_status = None;
		invalid.summary = summarize(&suite, &invalid.trials);
		assert!(invalid.validate().is_ok());

		let mut initial_passed = invalid.clone();
		initial_passed.trials[0].acceptance.initial_passed = true;
		assert!(initial_passed.validate().is_err());

		let mut missing_agent = invalid.clone();
		missing_agent.trials[0].agent = None;
		assert!(missing_agent.validate().is_err());

		let mut missing_scope = invalid.clone();
		missing_scope.trials[0].fixture.scope_checked = false;
		assert!(missing_scope.validate().is_err());
	}

	#[test]
	fn strict_validation_and_json_defaults() {
		assert!(parse_lab_suite_toml("schema_version = 1\nname = \"s\"\nrepetitions = 1\ntimeout_secs = 5\nmax_total_cost_usd = 1.0\nextra = 1").is_err());
		let mut invalid = suite();
		invalid.repetitions = 21;
		assert!(invalid.validate().is_err());
		let mut invalid = suite();
		invalid.cases[0].cargo_test_filter = Some("--nocapture".to_string());
		assert!(invalid.validate().is_err());
		let mut invalid = suite();
		invalid.cases[0].allowed_paths = vec!["src/../src/lib.rs".to_string()];
		assert!(invalid.validate().is_err());
		let mut invalid = candidate();
		invalid.max_turns = 201;
		assert!(invalid.validate().is_err());
		let mut invalid = candidate();
		invalid.model = String::new();
		assert!(invalid.validate().is_err());

		let suite = suite();
		let candidate = candidate();
		let mut report = report(
			&suite,
			&candidate,
			four_trials([true; 4], [0.1; 4], [true; 4]),
		);
		report.harness_version = "unknown".to_string();
		report.build_source_fingerprint = None;
		report.build_git_commit = None;
		let encoded = serde_json::to_string(&report).expect("serialize report");
		let decoded = parse_lab_run_report_json(&encoded).expect("strict round-trip");
		assert_eq!(decoded, report);
		let with_unknown =
			encoded.replace("\"complete\":true", "\"complete\":true,\"surprise\":1");
		assert!(parse_lab_run_report_json(&with_unknown).is_err());
	}

	#[test]
	fn fingerprints_are_canonical_and_semantic() {
		let mut reordered = suite();
		reordered.cases.swap(0, 1);
		assert_eq!(
			suite().fingerprint().unwrap(),
			reordered.fingerprint().unwrap()
		);

		let mut paths_unsorted = suite();
		paths_unsorted.cases[0].allowed_paths =
			vec!["src/main.rs".to_string(), "src/lib.rs".to_string()];
		let mut paths_sorted = suite();
		paths_sorted.cases[0].allowed_paths =
			vec!["src/lib.rs".to_string(), "src/main.rs".to_string()];
		assert_eq!(
			paths_unsorted.fingerprint().unwrap(),
			paths_sorted.fingerprint().unwrap()
		);

		let mut changed = suite();
		changed.cases[0].goal = "different goal".to_string();
		assert_ne!(
			suite().fingerprint().unwrap(),
			changed.fingerprint().unwrap()
		);
	}

	#[test]
	fn zero_verified_runs_are_comparable_but_not_self_certifying() {
		let suite = suite();
		let candidate = candidate();
		let baseline = report(
			&suite,
			&candidate,
			four_trials([false; 4], [0.1; 4], [true; 4]),
		);
		let candidate_report = report(
			&suite,
			&candidate,
			four_trials([false; 4], [0.1; 4], [true; 4]),
		);
		assert_eq!(baseline.summary.cost_per_verified_patch, None);
		let comparison =
			compare_reports(&baseline, &candidate_report, None).expect("comparable");
		assert!(comparison.passed);
		assert_eq!(comparison.candidate_verified_trials, 0);
		assert_eq!(comparison.cost_gate_status, "not_enforced");

		let enforced =
			compare_reports(&baseline, &candidate_report, Some(5.0)).expect("comparable");
		assert!(!enforced.passed);
		assert_eq!(enforced.cost_gate_status, "unavailable");
	}

	#[test]
	fn incomplete_trial_evaluations_are_rejected() {
		let suite = suite();
		let candidate = candidate();
		let mut trials = four_trials([false; 4], [0.1; 4], [true; 4]);
		trials[0].command.clear();
		let missing_command = report(&suite, &candidate, trials);
		assert!(missing_command.validate().is_err());

		let mut trials = four_trials([false; 4], [0.1; 4], [true; 4]);
		trials[0].acceptance.final_exit_code = None;
		let missing_exit_code = report(&suite, &candidate, trials);
		assert!(missing_exit_code.validate().is_err());

		let mut trials = four_trials([false; 4], [0.1; 4], [true; 4]);
		trials[0].agent = None;
		let missing_agent = report(&suite, &candidate, trials);
		assert!(missing_agent.validate().is_err());
	}
	#[test]
	fn validate_report_rejects_stale_candidate_fingerprint() {
		let suite = suite();
		let candidate = candidate();
		let valid = report(
			&suite,
			&candidate,
			four_trials([true; 4], [0.1; 4], [true; 4]),
		);
		assert!(valid.validate().is_ok());

		let mut stale = valid;
		stale.candidate_fingerprint = "0000000000000000".to_string();
		let error = stale.validate().unwrap_err();
		assert!(error.contains("candidate_fingerprint"), "{error}");
	}

	#[test]
	fn complete_reports_require_full_case_repetition_coverage() {
		let suite = suite();
		let candidate = candidate();
		let trials = four_trials([true, false, true, false], [0.1; 4], [true; 4]);

		let mut fewer_trials = trials.clone();
		fewer_trials.pop();
		let mut partial = report(&suite, &candidate, fewer_trials);
		let error = partial.validate().unwrap_err();
		assert!(
			error.contains("complete report must contain exactly"),
			"{error}"
		);

		partial.complete = false;
		assert!(partial.validate().is_ok());

		let mut wrong_cases = trials;
		wrong_cases[2].case_id = "third-case".to_string();
		let error = report(&suite, &candidate, wrong_cases)
			.validate()
			.unwrap_err();
		assert!(error.contains("distinct cases"), "{error}");
	}

	#[test]
	fn acceptance_flags_must_match_exit_codes_and_initial_must_fail() {
		let suite = suite();
		let candidate = candidate();
		let valid = report(
			&suite,
			&candidate,
			four_trials([true; 4], [0.1; 4], [true; 4]),
		);
		assert!(valid.validate().is_ok());

		let mut initial_green = valid.clone();
		for trial in &mut initial_green.trials {
			trial.acceptance.initial_exit_code = Some(0);
			trial.acceptance.initial_passed = true;
		}
		let error = initial_green.validate().unwrap_err();
		assert!(error.contains("initial pass"), "{error}");

		let mut initial_flag_drift = valid.clone();
		initial_flag_drift.trials[0].acceptance.initial_passed = true;
		let error = initial_flag_drift.validate().unwrap_err();
		assert!(error.contains("initial_passed"), "{error}");

		let mut final_flag_drift = valid.clone();
		final_flag_drift.trials[0].acceptance.final_exit_code = Some(1);
		let error = final_flag_drift.validate().unwrap_err();
		assert!(error.contains("final_passed"), "{error}");

		let mut final_exit_drift = valid;
		final_exit_drift.trials[0].verified = false;
		final_exit_drift.trials[0].acceptance.final_passed = false;
		final_exit_drift.trials[0].acceptance.final_exit_code = Some(0);
		final_exit_drift.summary = summarize(&suite, &final_exit_drift.trials);
		let error = final_exit_drift.validate().unwrap_err();
		assert!(error.contains("final_passed"), "{error}");
	}

	#[test]
	fn cross_fixture_identity_handles_different_repetition_sets_without_panicking() {
		let suite = suite();
		let candidate = candidate();
		let baseline = report(
			&suite,
			&candidate,
			four_trials([true; 4], [0.1; 4], [true; 4]),
		);
		let mut shifted_trials = four_trials([true; 4], [0.1; 4], [true; 4]);
		for trial in &mut shifted_trials {
			if trial.repetition == 2 {
				trial.repetition = 3;
			}
		}
		let shifted = report(&suite, &candidate, shifted_trials);

		let error =
			check_cross_fixture_identity(&group_by_case(&baseline), &group_by_case(&shifted))
				.expect_err("baseline repetition 2 must not be looked up as repetition 3");
		assert!(error.contains("repetition 2"), "{error}");

		let error = compare_reports(&baseline, &shifted, None).unwrap_err();
		assert!(error.contains("repetition"), "{error}");
	}

	#[test]
	fn incomplete_agent_with_completed_status_is_a_failed_trial() {
		let suite = suite();
		let candidate = candidate();
		let mut trials = four_trials([false; 4], [0.1; 4], [true; 4]);
		trials[0].status = "completed".to_string();
		let agent = trials[0].agent.as_mut().expect("agent");
		agent.status = "completed".to_string();
		agent.structured_status = Some("incomplete".to_string());
		assert!(trials[0].is_failed());

		let valid = report(&suite, &candidate, trials.clone());
		assert_eq!(valid.summary.failed_trials, 1);
		assert!(valid.validate().is_ok());
		assert!(!(valid.complete && valid.host_unchanged && valid.summary.failed_trials == 0));

		let mut stale_summary = report(
			&suite,
			&candidate,
			four_trials([false; 4], [0.1; 4], [true; 4]),
		);
		stale_summary.trials = trials;
		let error = stale_summary.validate().unwrap_err();
		assert!(error.contains("failed_trials"), "{error}");
	}
}
