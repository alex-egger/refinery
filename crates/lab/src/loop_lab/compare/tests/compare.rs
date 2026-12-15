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
fn compare_equal_runs_passes_without_claiming_anything() {
	let (baseline, candidate_report) = reports(
		four_trials([true; 4], [0.1; 4], [true; 4]),
		four_trials([true; 4], [0.1; 4], [true; 4]),
	);
	let comparison = compare_reports(&baseline, &candidate_report, with_cost_limit(0.0))
		.expect("comparable");
	assert!(comparison.passed, "{:?}", comparison.diagnostics);
	assert!(comparison.new_regressions.is_empty());
	assert!(comparison.significant_regressions.is_empty());
	assert_eq!(comparison.cost_gate_status, "passed");
	assert_eq!(comparison.attribution, "candidate");
	// Nothing disagreed, so there is no evidence in either direction. That is not a tie the
	// candidate earned, and it must not read as one.
	assert_eq!(comparison.verdict, "inconclusive");
	assert!(!comparison.significant);
	assert_eq!(comparison.mcnemar_p_value, 1.0);
	assert_eq!(comparison.paired_trials, 4);
	assert_eq!(comparison.both_verified, 4);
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
fn an_improvement_too_small_to_be_evidence_is_not_called_one() {
	let (baseline, candidate_report) = reports(
		four_trials([true, false, true, false], [0.1; 4], [true; 4]),
		four_trials([true, true, true, true], [0.1; 4], [true; 4]),
	);
	let comparison = compare(&baseline, &candidate_report).expect("comparable");
	assert!(comparison.passed, "{:?}", comparison.diagnostics);
	assert!(comparison.verified_rate_delta > 0.0);
	assert_eq!(comparison.cost_gate_status, "not_enforced");
	// Two of four pairs gained: 2 * P(X <= 0) for X ~ Binomial(2, 1/2) = 0.5.
	assert_eq!(comparison.candidate_only_verified, 2);
	assert_eq!(comparison.baseline_only_verified, 0);
	assert!((comparison.mcnemar_p_value - 0.5).abs() < 1e-12);
	assert!(!comparison.significant);
	assert_eq!(comparison.verdict, "inconclusive");
	assert!(
		comparison
			.cases
			.iter()
			.all(|case| case.verified_rate_delta > 0.0)
	);
}

#[test]
fn a_single_lost_trial_is_a_diagnostic_not_a_failure() {
	let mut candidate_trials = four_trials([true, true, true, true], [0.1; 4], [true; 4]);
	candidate_trials[1].verified = false;
	candidate_trials[1].acceptance.final_passed = false;
	candidate_trials[1].acceptance.final_exit_code = Some(1);
	candidate_trials[1].acceptance.held_out_passed = false;
	candidate_trials[1].acceptance.held_out_exit_code = Some(1);
	let (baseline, candidate_report) = reports(
		four_trials([true, true, true, true], [0.1; 4], [true; 4]),
		candidate_trials,
	);
	let comparison = compare(&baseline, &candidate_report).expect("comparable");
	// The rate fell and the case is named, and neither is a failure: one lost pair out of four
	// is what chance produces, and failing on it is how a good candidate gets thrown away.
	assert!(comparison.passed, "{:?}", comparison.diagnostics);
	assert_eq!(comparison.new_regressions, vec!["add-one".to_string()]);
	assert!(comparison.significant_regressions.is_empty());
	assert_eq!(comparison.verdict, "inconclusive");
	assert!(comparison.cases.iter().any(|case| case.regression));
	assert!(
		comparison
			.diagnostics
			.iter()
			.any(|line| line.contains("not evidence of a regression")),
		"{:?}",
		comparison.diagnostics
	);
}

#[test]
fn a_fall_no_single_case_can_show_is_still_caught_overall() {
	// Four lost pairs in a case of eight is p = 0.125, so neither case is significant alone.
	// Eight lost pairs across the run is p = 2/256, so the comparison still fails.
	let suite = wide_suite();
	let mut candidate_verified = [true; 16];
	for index in [0, 1, 2, 3, 8, 9, 10, 11] {
		candidate_verified[index] = false;
	}
	let (baseline, candidate_report) =
		wide_reports(grid(&suite, &[true; 16]), grid(&suite, &candidate_verified));
	let comparison = compare(&baseline, &candidate_report).expect("comparable");
	assert!(!comparison.passed);
	assert!(
		comparison.significant_regressions.is_empty(),
		"no case is significant alone"
	);
	assert_eq!(
		comparison.new_regressions,
		vec!["add-one".to_string(), "normalize-title".to_string()]
	);
	assert_eq!(comparison.verdict, "regressed");
	assert!((comparison.mcnemar_p_value - 2.0 / 256.0).abs() < 1e-12);
	assert!(
		comparison
			.diagnostics
			.iter()
			.any(|line| line.contains("8 matched pair(s) lost")),
		"{:?}",
		comparison.diagnostics
	);
}

#[test]
fn a_significant_regression_fails_and_names_the_cases() {
	let suite = wide_suite();
	let (baseline, candidate_report) =
		wide_reports(grid(&suite, &[true; 16]), grid(&suite, &[false; 16]));
	let comparison = compare(&baseline, &candidate_report).expect("comparable");
	assert!(!comparison.passed);
	assert_eq!(comparison.verdict, "regressed");
	assert!(comparison.significant);
	assert_eq!(comparison.baseline_only_verified, 16);
	assert_eq!(comparison.candidate_only_verified, 0);
	assert!((comparison.mcnemar_p_value - 2.0 / 65_536.0).abs() < 1e-12);
	assert_eq!(
		comparison.significant_regressions,
		vec!["add-one".to_string(), "normalize-title".to_string()]
	);
	assert!(
		comparison
			.diagnostics
			.iter()
			.any(|line| line.contains("significant regression in case `add-one`")),
		"{:?}",
		comparison.diagnostics
	);
}

#[test]
fn a_significant_improvement_is_reported_as_one() {
	let suite = wide_suite();
	let (baseline, candidate_report) =
		wide_reports(grid(&suite, &[false; 16]), grid(&suite, &[true; 16]));
	let comparison = compare(&baseline, &candidate_report).expect("comparable");
	assert!(comparison.passed, "{:?}", comparison.diagnostics);
	assert_eq!(comparison.verdict, "improved");
	assert!(comparison.significant);
	assert_eq!(comparison.candidate_only_verified, 16);
}

#[test]
fn compare_scope_violation_fails_independently_of_summary() {
	let mut trials = four_trials([true; 4], [0.1; 4], [true; 4]);
	trials[2].fixture.scope_passed = false;
	trials[2].verified = false;
	trials[2].acceptance.final_passed = false;
	trials[2].acceptance.final_exit_code = Some(1);
	trials[2].acceptance.held_out_passed = false;
	trials[2].acceptance.held_out_exit_code = Some(1);
	let (baseline, candidate_report) =
		reports(four_trials([true; 4], [0.1; 4], [true; 4]), trials);
	assert_eq!(candidate_report.summary.scope_violations, 1);
	let comparison = compare(&baseline, &candidate_report).expect("comparable");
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
	let (baseline, candidate_report) = reports(
		four_trials([true; 4], [0.1; 4], [true; 4]),
		four_trials([true; 4], [0.1; 4], [true; 4]),
	);

	let mut incomplete = candidate_report.clone();
	incomplete.complete = false;
	assert!(compare(&baseline, &incomplete).is_err());

	let mut host_changed = candidate_report.clone();
	host_changed.host_unchanged = false;
	assert!(compare(&baseline, &host_changed).is_err());

	let mut wrong_suite = candidate_report.clone();
	wrong_suite.suite_fingerprint = "0000000000000000".to_string();
	assert!(compare(&baseline, &wrong_suite).is_err());

	let mut wrong_name = candidate_report.clone();
	wrong_name.suite_name = "other-suite".to_string();
	assert!(compare(&baseline, &wrong_name).is_err());

	let mut wrong_executor = candidate_report.clone();
	wrong_executor.executor = "fake_executor".to_string();
	let error = compare(&baseline, &wrong_executor).unwrap_err();
	assert!(error.to_string().contains("executor mismatch"), "{error}");

	let mut wrong_repetitions = candidate_report.clone();
	wrong_repetitions.repetitions = 3;
	wrong_repetitions.summary.planned_trials = 6;
	assert!(compare(&baseline, &wrong_repetitions).is_err());

	let mut missing_case = candidate_report.clone();
	missing_case
		.trials
		.retain(|trial| trial.case_id == "add-one");
	missing_case.summary = summarize(&suite(), &missing_case.trials);
	assert!(compare(&baseline, &missing_case).is_err());

	let impossible_alpha = CompareOptions {
		alpha: 0.0,
		..CompareOptions::default()
	};
	assert!(compare_reports(&baseline, &candidate_report, impossible_alpha).is_err());
}

#[test]
fn compare_binds_fixture_identity_across_repetitions_and_reports() {
	let (baseline, candidate_report) = reports(
		four_trials([true; 4], [0.1; 4], [true; 4]),
		four_trials([true; 4], [0.1; 4], [true; 4]),
	);

	let mut cross_drift = candidate_report.clone();
	cross_drift.trials[0].fixture.digest = "fixture-b".to_string();
	cross_drift.trials[1].fixture.digest = "fixture-b".to_string();
	let error = compare(&baseline, &cross_drift).unwrap_err();
	assert!(
		error.to_string().contains("fixture identity mismatch"),
		"{error}"
	);

	let mut internal_drift = candidate_report.clone();
	internal_drift.trials[1].fixture.base_commit = "base-two".to_string();
	let error = compare(&baseline, &internal_drift).unwrap_err();
	assert!(
		error.to_string().contains("fixture identity drift"),
		"{error}"
	);
}

#[test]
fn compare_cost_gate_fail_closed_without_reported_cost() {
	let (baseline, candidate_report) = reports(
		four_trials([true; 4], [0.1; 4], [true; 4]),
		four_trials([true; 4], [0.1; 4], [true, true, true, false]),
	);
	assert_eq!(candidate_report.summary.cost_per_verified_patch, None);
	let enforced = compare_reports(&baseline, &candidate_report, with_cost_limit(10.0))
		.expect("comparable");
	assert!(!enforced.passed);
	assert_eq!(enforced.cost_gate_status, "unavailable");
	assert!(
		enforced
			.diagnostics
			.iter()
			.any(|line| line.contains("fail-closed"))
	);

	let unenforced = compare(&baseline, &candidate_report).expect("comparable");
	assert!(unenforced.passed);
	assert_eq!(unenforced.cost_gate_status, "not_enforced");
}

#[test]
fn compare_cost_gate_enforces_limit_including_failed_attempts() {
	let (baseline, within) = reports(
		four_trials([true, false, true, false], [0.1; 4], [true; 4]),
		four_trials([true, false, true, false], [0.11; 4], [true; 4]),
	);
	assert_eq!(baseline.summary.cost_per_verified_patch, Some(0.2));
	assert_eq!(within.summary.cost_per_verified_patch, Some(0.22));
	let passed =
		compare_reports(&baseline, &within, with_cost_limit(10.0)).expect("comparable");
	assert!(passed.passed, "{:?}", passed.diagnostics);
	assert_eq!(passed.cost_gate_status, "passed");
	assert!(
		passed
			.cost_delta_percent
			.is_some_and(|delta| (delta - 10.0).abs() < 1e-9)
	);

	let over = report(
		&suite(),
		&other_candidate(),
		four_trials([true, false, true, false], [0.2; 4], [true; 4]),
	);
	let failed = compare_reports(&baseline, &over, with_cost_limit(10.0)).expect("comparable");
	assert!(!failed.passed);
	assert_eq!(failed.cost_gate_status, "failed");
}

#[test]
fn a_delta_between_two_builds_is_refused_unless_it_is_asked_for() {
	let (baseline, mut different) = reports(
		four_trials([true; 4], [0.1; 4], [true; 4]),
		four_trials([true; 4], [0.1; 4], [true; 4]),
	);
	different.harness_version = "new-harness".to_string();
	different.build_git_commit = Some("cafebabe".to_string());

	let refused = compare(&baseline, &different).expect("comparable");
	assert!(
		!refused.passed,
		"a delta between two builds is not the candidate's"
	);
	assert_eq!(refused.attribution, "unattributable");
	assert!(!refused.build_identity_matches);
	assert_eq!(refused.baseline_harness_version, "test-harness");
	assert_eq!(refused.candidate_harness_version, "new-harness");
	assert!(
		refused
			.diagnostics
			.iter()
			.any(|line| line.contains("attribution fail-closed"))
	);
	assert!(
		refused
			.diagnostics
			.iter()
			.any(|line| line.contains("harness_version"))
	);

	let allowed = compare_reports(
		&baseline,
		&different,
		CompareOptions {
			allow_unattributable: true,
			..CompareOptions::default()
		},
	)
	.expect("comparable");
	assert!(allowed.passed, "{:?}", allowed.diagnostics);
	assert_eq!(
		allowed.attribution, "unattributable",
		"asking for it does not make the delta the candidate's"
	);
}

#[test]
fn two_runs_of_one_configuration_are_refused() {
	let suite = suite();
	let baseline = report(
		&suite,
		&candidate(),
		four_trials([true; 4], [0.1; 4], [true; 4]),
	);
	let same = report(
		&suite,
		&candidate(),
		four_trials([true; 4], [0.1; 4], [true; 4]),
	);
	let error = compare(&baseline, &same).unwrap_err();
	assert!(error.to_string().contains("nothing was changed"), "{error}");
}
