use super::*;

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
	assert!(error.to_string().contains("initial pass"), "{error}");

	let mut initial_flag_drift = valid.clone();
	initial_flag_drift.trials[0].acceptance.initial_passed = true;
	let error = initial_flag_drift.validate().unwrap_err();
	assert!(error.to_string().contains("initial_passed"), "{error}");

	let mut final_flag_drift = valid.clone();
	final_flag_drift.trials[0].acceptance.final_exit_code = Some(1);
	let error = final_flag_drift.validate().unwrap_err();
	assert!(error.to_string().contains("final_passed"), "{error}");

	let mut final_exit_drift = valid;
	final_exit_drift.trials[0].verified = false;
	final_exit_drift.trials[0].acceptance.final_passed = false;
	final_exit_drift.trials[0].acceptance.final_exit_code = Some(0);
	final_exit_drift.summary = summarize(&suite, &final_exit_drift.trials);
	let error = final_exit_drift.validate().unwrap_err();
	assert!(error.to_string().contains("final_passed"), "{error}");
}

#[test]
fn cross_fixture_identity_handles_different_repetition_sets_without_panicking() {
	let suite = suite();
	let baseline = report(
		&suite,
		&candidate(),
		four_trials([true; 4], [0.1; 4], [true; 4]),
	);
	let mut shifted_trials = four_trials([true; 4], [0.1; 4], [true; 4]);
	for trial in &mut shifted_trials {
		if trial.repetition == 2 {
			trial.repetition = 3;
		}
	}
	let shifted = report(&suite, &other_candidate(), shifted_trials);

	let error =
		check_cross_fixture_identity(&group_by_case(&baseline), &group_by_case(&shifted))
			.expect_err("baseline repetition 2 must not be looked up as repetition 3");
	assert!(error.to_string().contains("repetition 2"), "{error}");

	let error = compare(&baseline, &shifted).unwrap_err();
	assert!(error.to_string().contains("repetition"), "{error}");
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
	assert!(error.to_string().contains("failed_trials"), "{error}");
}
