//! Tests for the pure baseline comparator.

use super::*;
use crate::loop_lab::model::{
	AcceptanceRecord, AgentTelemetry, CandidateConfig, FixtureEvidence, LAB_SCHEMA_VERSION,
	LabSuite, parse_candidate_config_toml, parse_lab_run_report_json, parse_lab_suite_toml,
	summarize,
};
use refinery_base::Error;

fn suite() -> LabSuite {
	parse_lab_suite_toml(
		r#"
schema_version = 2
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
held_out_filter = "tests::held_out_adds_one"

[[cases]]
id = "normalize-title"
template = "fixtures/normalize-title"
goal = "Implement normalize_title."
allowed_paths = ["src/lib.rs"]
held_out_filter = "tests::held_out_trims_and_collapses_whitespace"
"#,
	)
	.expect("valid suite")
}

fn candidate() -> CandidateConfig {
	parse_candidate_config_toml(
		r#"
schema_version = 2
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

/// A second configuration, so a comparison has a change to attribute a delta to. Comparing a
/// run against another run of the same configuration measures noise and is refused.
fn other_candidate() -> CandidateConfig {
	parse_candidate_config_toml(
		r#"
schema_version = 2
name = "candidate-b"
model = "cheap"
max_turns = 20
max_tokens = 40000
max_cost_usd = 0.2
prompt_suffix = "read the tests before you change anything"
"#,
	)
	.expect("valid candidate")
}

/// The same two cases at eight repetitions each: sixteen matched pairs, which is the smallest
/// sample these tests can reach significance with. Four pairs never can, at any split.
fn wide_suite() -> LabSuite {
	parse_lab_suite_toml(
		r#"
schema_version = 2
name = "loop-lab-test"
repetitions = 8
timeout_secs = 60
max_total_cost_usd = 8.0

[[cases]]
id = "add-one"
template = "fixtures/arithmetic"
goal = "Implement add_one."
allowed_paths = ["src/lib.rs"]
cargo_test_filter = "tests::adds_one"
held_out_filter = "tests::held_out_adds_one"

[[cases]]
id = "normalize-title"
template = "fixtures/normalize-title"
goal = "Implement normalize_title."
allowed_paths = ["src/lib.rs"]
held_out_filter = "tests::held_out_trims_and_collapses_whitespace"
"#,
	)
	.expect("valid suite")
}

fn options() -> CompareOptions {
	CompareOptions::default()
}

fn with_cost_limit(limit: f64) -> CompareOptions {
	CompareOptions {
		max_cost_increase_percent: Some(limit),
		..CompareOptions::default()
	}
}

/// The default options, which is what most of these tests mean.
fn compare(baseline: &LabRunReport, candidate: &LabRunReport) -> Result<LabComparison, Error> {
	compare_reports(baseline, candidate, options())
}

/// A baseline and a candidate report under two different configurations, which is the only
/// shape a comparison accepts.
fn reports(
	baseline_trials: Vec<TrialRecord>,
	candidate_trials: Vec<TrialRecord>,
) -> (LabRunReport, LabRunReport) {
	let suite = suite();
	(
		report(&suite, &candidate(), baseline_trials),
		report(&suite, &other_candidate(), candidate_trials),
	)
}

fn wide_reports(
	baseline_trials: Vec<TrialRecord>,
	candidate_trials: Vec<TrialRecord>,
) -> (LabRunReport, LabRunReport) {
	let suite = wide_suite();
	(
		report(&suite, &candidate(), baseline_trials),
		report(&suite, &other_candidate(), candidate_trials),
	)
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
			held_out_initial_passed: false,
			held_out_initial_exit_code: Some(101),
			held_out_initial_log: "held out failed".to_string(),
			held_out_passed: verified,
			held_out_exit_code: Some(if verified { 0 } else { 1 }),
			held_out_log: "held out".to_string(),
			held_out_command: "[\"cargo\",\"test\",\"--\",\"tests::held_out\"]".to_string(),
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

/// Every case of `suite` at every repetition, in case order, verified or not as `verified`
/// says. One entry per trial; the pattern repeats if it is shorter than the grid.
fn grid(suite: &LabSuite, verified: &[bool]) -> Vec<TrialRecord> {
	let mut trials = Vec::new();
	let mut index = 0_usize;
	for case in &suite.cases {
		for repetition in 1..=suite.repetitions {
			trials.push(trial(
				&case.id,
				repetition,
				verified[index % verified.len()],
				true,
				0.1,
				10 + index as u64,
				true,
			));
			index += 1;
		}
	}
	trials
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

mod compare;
mod fingerprint;
mod validate;
