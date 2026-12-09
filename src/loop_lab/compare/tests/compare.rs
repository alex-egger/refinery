use super::*;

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
