use super::*;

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
