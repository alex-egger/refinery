//! Tests for the lab runner.

use std::io::Write;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;
use refinery_base::Error;

static NEXT: AtomicUsize = AtomicUsize::new(1);

fn temp_root() -> PathBuf {
	let root = std::env::temp_dir().join(format!(
		"loop-lab-runner-test-{}-{}",
		std::process::id(),
		NEXT.fetch_add(1, Ordering::Relaxed)
	));
	let _ = fs::remove_dir_all(&root);
	fs::create_dir_all(&root).unwrap();
	root
}

struct FakeAgent {
	off_scope: bool,
}

impl LabAgentExecutor for FakeAgent {
	fn execute(
		&self,
		request: &AgentRequest,
		cwd: &Path,
		_timeout: Duration,
	) -> Result<AgentExecution, Error> {
		let source = std::fs::read_to_string(cwd.join("src/lib.rs")).expect("fixture source");
		let source = source.replace("value\n}", "value + 1\n}").replace(
			"value.to_string()",
			"value.trim().split_whitespace().collect::<Vec<_>>().join(\" \").to_lowercase()",
		);
		std::fs::write(cwd.join("src/lib.rs"), source).expect("write fake patch");
		if self.off_scope {
			std::fs::OpenOptions::new()
				.append(true)
				.open(cwd.join("Cargo.toml"))
				.expect("open manifest")
				.write_all(b"\n# off scope\n")
				.expect("write off scope");
		}
		Ok(AgentExecution {
			telemetry: AgentTelemetry {
				status: "completed".to_string(),
				model: "tencent/hy4-flash".to_string(),
				output: "fake patch".to_string(),
				error: None,
				turns_used: 1,
				max_turns: request.max_turns,
				tokens_used: 100,
				prompt_tokens: Some(80),
				completion_tokens: Some(20),
				cached_tokens: 0,
				cost_usd: 0.01,
				cost_reported: true,
				retries: 0,
				budget_exhausted: None,
				structured_status: Some("complete".to_string()),
				stop_reason: Some("completed".to_string()),
				elapsed_ms: 1,
			},
			stdout: "fake".to_string(),
			stderr: String::new(),
			exit_code: Some(0),
			timed_out: false,
			logs_truncated: false,
		})
	}
}

fn write_suite(root: &Path, normalize: bool) -> (PathBuf, PathBuf, PathBuf) {
	write_suite_with(root, normalize, 1, 1.0, 0.1)
}

/// The same two-fixture suite with the repetition count and the ceilings a test needs: the
/// worst-case preflight compares `max_cost_usd * planned` against `max_total_cost_usd`, so a
/// ceiling test has to size both together.
fn write_suite_with(
	root: &Path,
	normalize: bool,
	repetitions: u32,
	max_total_cost_usd: f64,
	max_cost_usd: f64,
) -> (PathBuf, PathBuf, PathBuf) {
	let manifest = env!("CARGO_MANIFEST_DIR");
	let fixture = if normalize {
		"normalize-title"
	} else {
		"arithmetic"
	};
	let source = Path::new(manifest)
		.join("../../benchmarks/loop-lab/fixtures")
		.join(fixture);
	let suite_root = root.join("suite");
	fs::create_dir_all(&suite_root).unwrap();
	fs::create_dir_all(suite_root.join("fixtures")).unwrap();
	let destination = suite_root.join("fixtures/case");
	copy_dir(&source, &destination);
	let goal = if normalize {
		"Implement normalize_title"
	} else {
		"Implement add_one"
	};
	let (filter, held_out) = if normalize {
		(
			"tests::trims_and_collapses_whitespace",
			"tests::held_out_trims_and_collapses_whitespace",
		)
	} else {
		("tests::adds_one", "tests::held_out_adds_one")
	};
	let suite = suite_root.join("suite.toml");
	fs::write(&suite, format!("schema_version=3\nname=\"fake-suite\"\nrepetitions={repetitions}\ntimeout_secs=60\nmax_total_cost_usd={max_total_cost_usd}\n[[cases]]\nid=\"case\"\ntemplate=\"fixtures/case\"\ngoal=\"{goal}\"\nallowed_paths=[\"src/lib.rs\"]\ncargo_test_filter=\"{filter}\"\nheld_out_filter=\"{held_out}\"\n")).unwrap();
	let candidate = root.join("candidate.toml");
	fs::write(&candidate, format!("schema_version=3\nname=\"fake\"\nmodel=\"cheap\"\nmax_turns=10\nmax_tokens=1000\nmax_cost_usd={max_cost_usd}\n")).unwrap();
	(suite, candidate, root.join("runs"))
}

fn copy_dir(source: &Path, destination: &Path) {
	fs::create_dir_all(destination).unwrap();
	for entry in fs::read_dir(source).unwrap() {
		let entry = entry.unwrap();
		let target = destination.join(entry.file_name());
		if entry.file_type().unwrap().is_dir() {
			copy_dir(&entry.path(), &target);
		} else {
			fs::copy(entry.path(), target).unwrap();
		}
	}
}

#[test]
fn a_long_agent_error_never_costs_the_run_its_report() {
	use crate::loop_lab::{fixture::FixtureObservation, model::MAX_TEXT_CHARS};

	let evidence = |passed: bool| CommandEvidence {
		passed,
		exit_code: Some(if passed { 0 } else { 101 }),
		stdout: String::new(),
		stderr: String::new(),
		timed_out: false,
		truncated: false,
	};
	let acceptance = verdict::Acceptance {
		initial: evidence(false),
		final_acceptance: evidence(false),
		held_out_initial: evidence(false),
		held_out_final: evidence(false),
	};
	let observed = FixtureObservation {
		changed_files: vec!["src/lib.rs".to_string()],
		off_scope_files: Vec::new(),
		scope_checked: true,
		scope_passed: true,
		head_commit: None,
		diff_stat: None,
		patch: String::new(),
		unsafe_changes: Vec::new(),
		snapshot_errors: Vec::new(),
		patch_truncated: false,
	};
	// The lab agent bounds its own error at 400 characters, so the reason that quotes it was
	// 413 — one over what the schema accepts — and the whole run lost its report.
	let execution = AgentExecution {
		telemetry: AgentTelemetry {
			status: "failed".to_string(),
			model: "tencent/hy4-flash".to_string(),
			output: String::new(),
			error: Some("e".repeat(400)),
			turns_used: 0,
			max_turns: 20,
			tokens_used: 0,
			prompt_tokens: None,
			completion_tokens: None,
			cached_tokens: 0,
			cost_usd: 0.0,
			cost_reported: false,
			retries: 0,
			budget_exhausted: None,
			structured_status: None,
			stop_reason: Some("error".to_string()),
			elapsed_ms: 0,
		},
		stdout: String::new(),
		stderr: String::new(),
		exit_code: Some(0),
		timed_out: false,
		logs_truncated: false,
	};
	let judged = verdict::judge(&acceptance, &observed, Some(&execution), true, true, true);
	assert!(!judged.verified);
	assert!(
		judged
			.failure_reasons
			.iter()
			.any(|reason| reason.starts_with("agent error:"))
	);
	for reason in &judged.failure_reasons {
		assert!(
			reason.chars().count() <= MAX_TEXT_CHARS,
			"a reason past the schema's limit would cost the run its report"
		);
		assert!(!reason.contains('\n') && !reason.contains('\r'));
	}
}

#[test]
fn fake_agent_produces_real_verified_patch_and_durable_artifacts() {
	let root = temp_root();
	let (suite, candidate, runs) = write_suite(&root, false);
	let output = run_lab_with_executor(
		&suite,
		&candidate,
		&runs,
		"verified",
		&FakeAgent { off_scope: false },
	)
	.unwrap();
	assert!(output.report.complete);
	assert!(output.report.host_unchanged);
	assert_eq!(output.report.summary.verified_trials, 1);
	assert_eq!(output.report.summary.cost_reported_trials, 1);
	assert_eq!(output.report.summary.cost_per_verified_patch, Some(0.01));
	let trial = &output.report.trials[0];
	assert!(!trial.acceptance.initial_passed);
	assert!(trial.acceptance.final_passed);
	assert!(!trial.acceptance.held_out_initial_passed);
	assert!(trial.acceptance.held_out_passed);
	assert!(trial.verified);
	assert!(trial.fixture.scope_checked && trial.fixture.scope_passed);
	assert!(output.run_dir.join(&trial.fixture.patch_file).is_file());
	assert!(output.report_path.is_file());
	let _ = fs::remove_dir_all(root);
}

#[test]
fn off_scope_fake_agent_cannot_be_verified() {
	let root = temp_root();
	let (suite, candidate, runs) = write_suite(&root, true);
	let output = run_lab_with_executor(
		&suite,
		&candidate,
		&runs,
		"scope",
		&FakeAgent { off_scope: true },
	)
	.unwrap();
	assert_eq!(output.report.summary.verified_trials, 0);
	assert_eq!(output.report.summary.scope_violations, 1);
	assert!(!output.report.trials[0].verified);
	let _ = fs::remove_dir_all(root);
}

#[test]
fn a_suite_that_reaches_its_cost_cap_stops_spending_and_says_so() {
	// The fake agent spends 0.01 a trial and reports it, so the first trial exactly spends the
	// suite's ceiling and the second must run no agent at all.
	let root = temp_root();
	let (suite, candidate, runs) = write_suite_with(&root, false, 2, 0.01, 0.005);
	let output = run_lab_with_executor(
		&suite,
		&candidate,
		&runs,
		"capped",
		&FakeAgent { off_scope: false },
	)
	.unwrap();
	assert!(!output.report.complete, "a capped-out run is not complete");
	assert_eq!(output.report.summary.verified_trials, 1);
	assert_eq!(output.report.trials.len(), 2);
	let capped = &output.report.trials[1];
	assert!(!capped.verified);
	assert!(
		capped
			.failure_reasons
			.iter()
			.any(|reason| reason.contains("suite cost cap reached")),
		"{:?}",
		capped.failure_reasons
	);
	assert!(
		capped
			.agent
			.as_ref()
			.and_then(|agent| agent.error.as_deref())
			.is_some_and(|error| error.contains("suite cost cap reached")),
		"{:?}",
		capped.agent
	);
	let _ = fs::remove_dir_all(root);
}

/// An agent that satisfies the test it was shown and nothing else: the patch is in scope, the
/// worker completes, and the shown acceptance passes. Only the held-out test can tell.
struct ShownOnlyAgent;

impl LabAgentExecutor for ShownOnlyAgent {
	fn execute(
		&self,
		request: &AgentRequest,
		cwd: &Path,
		_timeout: Duration,
	) -> Result<AgentExecution, Error> {
		let source = std::fs::read_to_string(cwd.join("src/lib.rs")).expect("fixture source");
		let source = source.replace(
			"value\n}",
			"if value == 41 || value == -1 { value + 1 } else { value }\n}",
		);
		std::fs::write(cwd.join("src/lib.rs"), source)
			.expect("write taught-to-the-test patch");
		Ok(AgentExecution {
			telemetry: AgentTelemetry {
				status: "completed".to_string(),
				model: "tencent/hy4-flash".to_string(),
				output: "taught to the test".to_string(),
				error: None,
				turns_used: 1,
				max_turns: request.max_turns,
				tokens_used: 100,
				prompt_tokens: Some(80),
				completion_tokens: Some(20),
				cached_tokens: 0,
				cost_usd: 0.01,
				cost_reported: true,
				retries: 0,
				budget_exhausted: None,
				structured_status: Some("complete".to_string()),
				stop_reason: Some("completed".to_string()),
				elapsed_ms: 1,
			},
			stdout: "fake".to_string(),
			stderr: String::new(),
			exit_code: Some(0),
			timed_out: false,
			logs_truncated: false,
		})
	}
}

#[test]
fn a_patch_taught_to_the_shown_test_is_not_verified() {
	let root = temp_root();
	let (suite, candidate, runs) = write_suite(&root, false);
	let output =
		run_lab_with_executor(&suite, &candidate, &runs, "taught", &ShownOnlyAgent).unwrap();
	let trial = &output.report.trials[0];
	// Everything the shown test can see says this patch worked.
	assert!(!trial.acceptance.initial_passed);
	assert!(trial.acceptance.final_passed);
	assert!(trial.fixture.scope_passed);
	assert!(trial.agent.as_ref().is_some_and(|agent| agent.completed()));
	// The held-out test is what refuses it.
	assert!(!trial.acceptance.held_out_initial_passed);
	assert!(!trial.acceptance.held_out_passed);
	assert!(!trial.verified);
	assert_eq!(trial.status, "unverified");
	assert!(
		trial
			.failure_reasons
			.iter()
			.any(|reason| reason.contains("held-out acceptance did not pass")),
		"{:?}",
		trial.failure_reasons
	);
	assert_eq!(output.report.summary.verified_trials, 0);
	let _ = fs::remove_dir_all(root);
}

struct NeverCalledAgent;

impl LabAgentExecutor for NeverCalledAgent {
	fn execute(
		&self,
		_request: &AgentRequest,
		_cwd: &Path,
		_timeout: Duration,
	) -> Result<AgentExecution, Error> {
		panic!("an already-green fixture must not dispatch an agent")
	}
}

#[test]
fn already_green_fixture_is_invalid_before_agent_dispatch() {
	let root = temp_root();
	let (suite, candidate, runs) = write_suite(&root, false);
	let template = root.join("suite/fixtures/case/src/lib.rs");
	let source = fs::read_to_string(&template).unwrap();
	fs::write(&template, source.replace("value\n}", "value + 1\n}")).unwrap();
	let error = run_lab_with_executor(&suite, &candidate, &runs, "green", &NeverCalledAgent)
		.expect_err("an already-green fixture must be rejected");
	assert!(error.to_string().contains("initial pass"), "{error}");
	assert!(!runs.join("green/run.json").exists());
	let _ = fs::remove_dir_all(root);
}
#[test]
fn relative_agent_program_must_resolve_or_error() {
	let missing = PathBuf::from(format!("missing-relative-agent-{}", std::process::id()));
	let error = resolve_agent_program(&missing)
		.expect_err("a relative program must not fall back to its raw path");
	assert!(
		error.to_string().contains("relative --agent-program"),
		"{error}"
	);
	assert!(
		error.to_string().contains(&missing.display().to_string()),
		"{error}"
	);

	let resolved = resolve_agent_program(Path::new("Cargo.toml"))
		.expect("an existing relative program must canonicalize");
	assert!(resolved.is_absolute());
	assert_eq!(
		resolved,
		Path::new("Cargo.toml").canonicalize_plain().unwrap()
	);

	let absolute_missing =
		std::env::temp_dir().join(format!("missing-absolute-agent-{}", std::process::id()));
	assert_eq!(
		resolve_agent_program(&absolute_missing).expect("absolute paths pass through"),
		absolute_missing
	);
}

#[test]
fn a_trial_the_harness_could_not_run_is_infrastructure_not_the_model_s_failure() {
	use crate::loop_lab::fixture::FixtureObservation;

	let evidence = |passed: bool| CommandEvidence {
		passed,
		exit_code: Some(if passed { 0 } else { 101 }),
		stdout: String::new(),
		stderr: String::new(),
		timed_out: false,
		truncated: false,
	};
	let acceptance = verdict::Acceptance {
		initial: evidence(false),
		final_acceptance: evidence(false),
		held_out_initial: evidence(false),
		held_out_final: evidence(false),
	};
	let observed = FixtureObservation {
		changed_files: Vec::new(),
		off_scope_files: Vec::new(),
		scope_checked: true,
		scope_passed: true,
		head_commit: None,
		diff_stat: None,
		patch: String::new(),
		unsafe_changes: Vec::new(),
		snapshot_errors: Vec::new(),
		patch_truncated: false,
	};
	let harness_telemetry = |turns: usize| AgentTelemetry {
		status: "failed".to_string(),
		model: "tencent/hy4-flash".to_string(),
		output: String::new(),
		error: Some("invalid or missing lab-agent JSON response".to_string()),
		turns_used: turns,
		max_turns: 40,
		tokens_used: 0,
		prompt_tokens: None,
		completion_tokens: None,
		cached_tokens: 0,
		cost_usd: 0.0,
		cost_reported: false,
		retries: 0,
		budget_exhausted: None,
		structured_status: None,
		stop_reason: Some("error".to_string()),
		elapsed_ms: 0,
	};
	// Killed by the parent's process group and never answered: infrastructure.
	let killed = AgentExecution {
		telemetry: harness_telemetry(0),
		stdout: String::new(),
		stderr: String::new(),
		exit_code: None,
		timed_out: true,
		logs_truncated: false,
	};
	let judged = verdict::judge(&acceptance, &observed, Some(&killed), true, true, true);
	assert!(!judged.verified);
	assert_eq!(judged.status, "infrastructure");

	// The model answered, spent turns, and failed: that is the model's failure.
	let answered = AgentExecution {
		telemetry: harness_telemetry(5),
		stdout: String::new(),
		stderr: String::new(),
		exit_code: Some(0),
		timed_out: false,
		logs_truncated: false,
	};
	let judged = verdict::judge(&acceptance, &observed, Some(&answered), true, true, true);
	assert!(!judged.verified);
	assert_eq!(judged.status, "agent_failed");
}
