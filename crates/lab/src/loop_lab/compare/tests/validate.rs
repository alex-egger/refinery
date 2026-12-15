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
	let (baseline, candidate_report) = reports(
		four_trials([false; 4], [0.1; 4], [true; 4]),
		four_trials([false; 4], [0.1; 4], [true; 4]),
	);
	assert_eq!(baseline.summary.cost_per_verified_patch, None);
	let comparison = compare(&baseline, &candidate_report).expect("comparable");
	assert!(comparison.passed);
	assert_eq!(comparison.candidate_verified_trials, 0);
	assert_eq!(comparison.cost_gate_status, "not_enforced");
	assert_eq!(comparison.neither_verified, 4);
	assert_eq!(comparison.verdict, "inconclusive");

	let enforced = compare_reports(&baseline, &candidate_report, with_cost_limit(5.0))
		.expect("comparable");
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
fn a_patch_that_only_satisfies_the_shown_test_cannot_be_verified() {
	let suite = suite();
	let candidate = candidate();
	let mut trials = four_trials([true; 4], [0.1; 4], [true; 4]);
	// The shown test passes and the patch is in scope and the agent completed: everything the
	// version 1 report would have called verified.
	trials[0].acceptance.held_out_passed = false;
	trials[0].acceptance.held_out_exit_code = Some(101);
	let mut taught = report(&suite, &candidate, trials);
	let error = taught.validate().unwrap_err();
	assert!(error.to_string().contains("held-out pass"), "{error}");

	// And a held-out test that never ran is not evidence either way.
	let mut unevaluated = report(
		&suite,
		&candidate,
		four_trials([true; 4], [0.1; 4], [true; 4]),
	);
	unevaluated.trials[0].acceptance.held_out_exit_code = None;
	let error = unevaluated.validate().unwrap_err();
	assert!(
		error.to_string().contains("held-out acceptance exit codes"),
		"{error}"
	);

	// Nor is one that passed before the patch was made.
	let mut already_green = report(
		&suite,
		&candidate,
		four_trials([true; 4], [0.1; 4], [true; 4]),
	);
	already_green.trials[0].acceptance.held_out_initial_passed = true;
	already_green.trials[0]
		.acceptance
		.held_out_initial_exit_code = Some(0);
	let error = already_green.validate().unwrap_err();
	assert!(
		error.to_string().contains("held-out initial pass"),
		"{error}"
	);

	// The shown and held-out filters must not be the same test.
	let mut same_test = suite.clone();
	same_test.cases[0].held_out_filter = same_test.cases[0].cargo_test_filter.clone().unwrap();
	let error = same_test.validate().unwrap_err();
	assert!(error.to_string().contains("holds out nothing"), "{error}");

	// A version 1 report is refused outright rather than compared.
	let mut old = report(
		&suite,
		&candidate,
		four_trials([true; 4], [0.1; 4], [true; 4]),
	);
	old.schema_version = 1;
	let error = old.validate().unwrap_err();
	assert!(error.to_string().contains("schema_version"), "{error}");

	taught.trials[0].verified = false;
	taught.summary = summarize(&suite, &taught.trials);
	assert!(
		taught.validate().is_ok(),
		"an unverified trial may fail a held-out test"
	);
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
	assert!(
		error.to_string().contains("candidate_fingerprint"),
		"{error}"
	);
}

#[test]
fn a_convoy_candidate_names_a_topology_the_comparator_can_tell_from_a_worker() {
	let with_topology = parse_candidate_config_toml(
		r#"
schema_version = 3
name = "convoy"
model = "glm"
max_turns = 20
max_cost_usd = 0.2

[topology]
lead_role = "lead"
worker_role = "engineer"
worker_model = "cheap"
depth = 2
"#,
	)
	.expect("valid convoy candidate");
	let without = parse_candidate_config_toml(
		r#"
schema_version = 3
name = "convoy"
model = "glm"
max_turns = 20
max_cost_usd = 0.2
"#,
	)
	.expect("valid single-worker candidate");

	// The topology is part of what a delta is attributed to: same name and model, different
	// machinery, different fingerprint, so the comparator never reads one as the other.
	assert_ne!(
		with_topology.fingerprint().unwrap(),
		without.fingerprint().unwrap()
	);
	let again = parse_candidate_config_toml(
		r#"
schema_version = 3
name = "convoy"
model = "glm"
max_turns = 20
max_cost_usd = 0.2

[topology]
depth = 2
lead_role = "lead"
worker_model = "cheap"
worker_role = "engineer"
"#,
	)
	.expect("valid convoy candidate");
	assert_eq!(
		with_topology.fingerprint().unwrap(),
		again.fingerprint().unwrap()
	);
}

#[test]
fn an_unrunnable_convoy_topology_is_refused_when_the_candidate_loads() {
	let bad_role = parse_candidate_config_toml(
		r#"
schema_version = 3
name = "convoy"
model = "glm"
max_turns = 20
max_cost_usd = 0.2

[topology]
lead_role = "not-a-role"
worker_role = "engineer"
worker_model = "cheap"
depth = 2
"#,
	)
	.unwrap_err();
	assert!(bad_role.to_string().contains("lead_role"), "{bad_role}");

	let bad_model = parse_candidate_config_toml(
		r#"
schema_version = 3
name = "convoy"
model = "glm"
max_turns = 20
max_cost_usd = 0.2

[topology]
lead_role = "lead"
worker_role = "engineer"
worker_model = ""
depth = 2
"#,
	)
	.unwrap_err();
	assert!(
		bad_model.to_string().contains("worker_model"),
		"{bad_model}"
	);

	let bad_depth = parse_candidate_config_toml(
		r#"
schema_version = 3
name = "convoy"
model = "glm"
max_turns = 20
max_cost_usd = 0.2

[topology]
lead_role = "lead"
worker_role = "engineer"
worker_model = "cheap"
depth = 0
"#,
	)
	.unwrap_err();
	assert!(
		bad_depth.to_string().contains("topology.depth"),
		"{bad_depth}"
	);

	let unknown_field = parse_candidate_config_toml(
		r#"
schema_version = 3
name = "convoy"
model = "glm"
max_turns = 20
max_cost_usd = 0.2

[topology]
lead_role = "lead"
worker_role = "engineer"
worker_model = "cheap"
depth = 2
form = "star"
"#,
	)
	.unwrap_err();
	assert!(
		unknown_field.to_string().contains("unknown field"),
		"{unknown_field}"
	);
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
		error
			.to_string()
			.contains("complete report must contain exactly"),
		"{error}"
	);

	partial.complete = false;
	assert!(partial.validate().is_ok());

	let mut wrong_cases = trials;
	wrong_cases[2].case_id = "third-case".to_string();
	let error = report(&suite, &candidate, wrong_cases)
		.validate()
		.unwrap_err();
	assert!(error.to_string().contains("distinct cases"), "{error}");
}

#[test]
fn a_candidate_s_tool_switches_are_load_time_errors_or_a_different_fingerprint() {
	let switched = parse_candidate_config_toml(
		r#"
schema_version = 3
name = "lean"
model = "glm"
max_turns = 20
max_cost_usd = 0.2
leave_out = ["web_fetch", "web_search"]
"#,
	)
	.expect("valid switched candidate");
	let plain = parse_candidate_config_toml(
		r#"
schema_version = 3
name = "lean"
model = "glm"
max_turns = 20
max_cost_usd = 0.2
"#,
	)
	.expect("valid plain candidate");
	// The switch is part of what a delta is attributed to: same name and model, a different
	// set of offered tools, a different fingerprint.
	assert_ne!(
		switched.fingerprint().unwrap(),
		plain.fingerprint().unwrap()
	);
	let reordered = parse_candidate_config_toml(
		r#"
schema_version = 3
name = "lean"
model = "glm"
max_turns = 20
max_cost_usd = 0.2
leave_out = ["web_search", "web_fetch"]
"#,
	)
	.expect("valid switched candidate");
	assert_eq!(
		switched.fingerprint().unwrap(),
		reordered.fingerprint().unwrap()
	);

	let unknown = parse_candidate_config_toml(
		r#"
schema_version = 3
name = "lean"
model = "glm"
max_turns = 20
max_cost_usd = 0.2
leave_out = ["not_a_tool"]
"#,
	)
	.unwrap_err();
	assert!(unknown.to_string().contains("not_a_tool"), "{unknown}");

	let both = parse_candidate_config_toml(
		r#"
schema_version = 3
name = "lean"
model = "glm"
max_turns = 20
max_cost_usd = 0.2
leave_out = ["web_fetch"]
keep_only = ["read_file"]
"#,
	)
	.unwrap_err();
	assert!(both.to_string().contains("one of them"), "{both}");

	let keeps_nothing = parse_candidate_config_toml(
		r#"
schema_version = 3
name = "lean"
model = "glm"
max_turns = 20
max_cost_usd = 0.2
keep_only = []
"#,
	)
	.unwrap_err();
	assert!(
		keeps_nothing.to_string().contains("would offer nothing"),
		"{keeps_nothing}"
	);

	// An empty leave_out is no switch at all, so it fingerprints as the plain candidate.
	let subtracts_nothing = parse_candidate_config_toml(
		r#"
schema_version = 3
name = "lean"
model = "glm"
max_turns = 20
max_cost_usd = 0.2
leave_out = []
"#,
	)
	.expect("empty switch normalizes away");
	assert_eq!(
		subtracts_nothing.fingerprint().unwrap(),
		plain.fingerprint().unwrap()
	);
}
