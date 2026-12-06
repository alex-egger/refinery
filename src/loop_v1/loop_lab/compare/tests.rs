//! Tests for the pure baseline comparator.

use super::*;
use crate::loop_v1::loop_lab::model::{
	AcceptanceRecord, AgentTelemetry, CandidateConfig, FixtureEvidence, LabSuite,
	parse_candidate_config_toml, parse_lab_run_report_json, parse_lab_suite_toml, summarize,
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

fn four_trials(verified: [bool; 4], costs: [f64; 4], reported: [bool; 4]) -> Vec<TrialRecord> {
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
	let comparison = compare_reports(&baseline, &candidate_report, None).expect("comparable");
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
	let comparison = compare_reports(&baseline, &candidate_report, None).expect("comparable");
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
	let comparison = compare_reports(&baseline, &candidate_report, None).expect("comparable");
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

	let unenforced = compare_reports(&baseline, &candidate_report, None).expect("comparable");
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
	let comparison = compare_reports(&baseline, &candidate_report, None).expect("comparable");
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
