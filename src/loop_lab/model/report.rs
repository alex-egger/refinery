//! Aggregate run summary and report validation, recomputed honestly from the trials.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::suite::{CandidateConfig, LabSuite};
use super::trial::TrialRecord;
use super::validate::{validate_cost, validate_nonempty};
use super::{
	DEFAULT_EXECUTOR, DEFAULT_HARNESS_VERSION, LAB_SCHEMA_VERSION, MAX_CASES, MAX_NAME_CHARS,
	MAX_REPETITIONS, MAX_TOKEN_CHARS, MAX_TRIALS,
};

/// Honest aggregate statistics for a run. Cost per verified patch includes *all* completed trial
/// costs (failed attempts cost money) and is available only when every completed trial reported
/// provider cost and at least one patch was verified.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RunSummary {
	pub planned_trials: usize,
	pub completed_trials: usize,
	pub verified_trials: usize,
	pub failed_trials: usize,
	pub scope_violations: usize,
	pub total_tokens: u64,
	pub token_reported_trials: usize,
	pub total_cost_usd: f64,
	pub cost_reported_trials: usize,
	#[serde(default)]
	pub cost_per_verified_patch: Option<f64>,
	#[serde(default)]
	pub p50_latency_ms: Option<u64>,
	#[serde(default)]
	pub p95_latency_ms: Option<u64>,
	pub total_retries: u32,
	pub total_turns: usize,
}

/// Complete, serializable record of one Loop Lab run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LabRunReport {
	pub schema_version: u32,
	pub suite_name: String,
	pub suite_fingerprint: String,
	pub candidate_name: String,
	pub candidate_fingerprint: String,
	pub candidate: CandidateConfig,
	pub repetitions: u32,
	#[serde(default = "default_executor")]
	pub executor: String,
	#[serde(default = "default_harness_version")]
	pub harness_version: String,
	#[serde(default)]
	pub build_source_fingerprint: Option<String>,
	#[serde(default)]
	pub build_git_commit: Option<String>,
	pub host_unchanged: bool,
	pub complete: bool,
	pub trials: Vec<TrialRecord>,
	pub summary: RunSummary,
}

fn default_harness_version() -> String {
	DEFAULT_HARNESS_VERSION.to_string()
}

fn default_executor() -> String {
	DEFAULT_EXECUTOR.to_string()
}

/// Nearest-rank percentile over an already sorted slice (p95 of 20 samples is rank 19).
fn nearest_rank_ms(sorted: &[u64], percentile: f64) -> Option<u64> {
	if sorted.is_empty() {
		return None;
	}
	let rank = ((percentile * sorted.len() as f64).ceil() as usize).clamp(1, sorted.len());
	Some(sorted[rank - 1])
}

/// Cost per verified patch derived directly from trials, never from a self-reported summary.
/// Missing or non-finite provider cost on *any* completed trial fails closed.
pub(crate) fn honest_cost_per_verified(trials: &[TrialRecord]) -> Option<f64> {
	let completed = trials.iter().filter_map(|trial| trial.agent.as_ref());
	let mut total = 0.0_f64;
	let mut count = 0_usize;
	for agent in completed {
		if !agent.cost_reported || !agent.cost_usd.is_finite() || agent.cost_usd < 0.0 {
			return None;
		}
		total += agent.cost_usd;
		count += 1;
	}
	if count == 0 {
		return None;
	}
	let verified = trials.iter().filter(|trial| trial.verified).count();
	if verified == 0 {
		return None;
	}
	let value = total / verified as f64;
	value.is_finite().then_some(value)
}

/// Compute [`RunSummary`] from a suite and its observed trials. Completed = agent telemetry
/// present; failed = explicit failure reasons, a failure-like status, or an agent that did not
/// report structured completion (a subset may also be completed). Latency percentiles use
/// nearest-rank over completed trials only.
pub(crate) fn summarize(suite: &LabSuite, trials: &[TrialRecord]) -> RunSummary {
	let planned_trials = suite.cases.len().saturating_mul(suite.repetitions as usize);
	summarize_trials(trials, planned_trials)
}

/// Summary core shared with report validation so a stored summary cannot drift from its trials.
fn summarize_trials(trials: &[TrialRecord], planned_trials: usize) -> RunSummary {
	let completed = trials
		.iter()
		.filter(|trial| trial.agent.is_some())
		.collect::<Vec<_>>();
	let mut latencies = completed
		.iter()
		.map(|trial| trial.duration_ms)
		.collect::<Vec<_>>();
	latencies.sort_unstable();

	let mut total_tokens = 0_u64;
	let mut token_reported_trials = 0_usize;
	let mut total_cost_usd = 0.0_f64;
	let mut cost_reported_trials = 0_usize;
	let mut total_retries = 0_u32;
	let mut total_turns = 0_usize;
	for trial in &completed {
		let agent = trial.agent.as_ref().expect("filtered completed trial");
		total_tokens = total_tokens.saturating_add(agent.tokens_used);
		if agent.prompt_tokens.is_some() || agent.completion_tokens.is_some() {
			token_reported_trials += 1;
		}
		if agent.cost_usd.is_finite() && agent.cost_usd >= 0.0 {
			total_cost_usd += agent.cost_usd;
			if agent.cost_reported {
				cost_reported_trials += 1;
			}
		}
		total_retries = total_retries.saturating_add(agent.retries);
		total_turns = total_turns.saturating_add(agent.turns_used);
	}

	RunSummary {
		planned_trials,
		completed_trials: completed.len(),
		verified_trials: trials.iter().filter(|trial| trial.verified).count(),
		failed_trials: trials.iter().filter(|trial| trial.is_failed()).count(),
		scope_violations: trials
			.iter()
			.filter(|trial| trial.fixture.scope_checked && !trial.fixture.scope_passed)
			.count(),
		total_tokens,
		token_reported_trials,
		total_cost_usd,
		cost_reported_trials,
		cost_per_verified_patch: honest_cost_per_verified(trials),
		p50_latency_ms: nearest_rank_ms(&latencies, 0.50),
		p95_latency_ms: nearest_rank_ms(&latencies, 0.95),
		total_retries,
		total_turns,
	}
}

fn same_count(field: &str, stored: usize, observed: usize) -> Result<(), String> {
	if stored == observed {
		Ok(())
	} else {
		Err(format!("summary.{field} {stored} != observed {observed}"))
	}
}

fn same_cost(field: &str, stored: f64, observed: f64) -> Result<(), String> {
	let tolerance = 1e-9 * (1.0 + stored.abs().max(observed.abs()));
	if (stored - observed).abs() <= tolerance {
		Ok(())
	} else {
		Err(format!("summary.{field} {stored} != observed {observed}"))
	}
}

fn same_optional_cost(
	field: &str,
	stored: Option<f64>,
	observed: Option<f64>,
) -> Result<(), String> {
	match (stored, observed) {
		(Some(stored), Some(observed)) => same_cost(field, stored, observed),
		(None, None) => Ok(()),
		_ => Err(format!(
			"summary.{field} {stored:?} != observed {observed:?}"
		)),
	}
}

/// Validate a report's internal consistency. Every trial must record an actually executed
/// acceptance evaluation (argv, both exit codes agreeing with their pass booleans, agent
/// telemetry) so a run with zero verified patches cannot hide unexecuted fixtures. Scope is
/// checked on every trial, verified patches must have failed before the patch, passed after it,
/// stayed in scope, and have a completed agent (with `structured_status = "complete"` when
/// supplied). The candidate fingerprint must match the embedded configuration, complete reports
/// must cover the full planned case/repetition grid, and stored summary metrics must match an
/// independent recomputation from trials.
pub(crate) fn validate_report(report: &LabRunReport) -> Result<(), String> {
	if report.schema_version != LAB_SCHEMA_VERSION {
		return Err(format!(
			"unsupported LabRunReport schema_version {}; expected {LAB_SCHEMA_VERSION}",
			report.schema_version
		));
	}
	validate_nonempty("suite_name", &report.suite_name, MAX_NAME_CHARS, false)?;
	validate_nonempty(
		"candidate_name",
		&report.candidate_name,
		MAX_NAME_CHARS,
		false,
	)?;
	validate_nonempty(
		"suite_fingerprint",
		&report.suite_fingerprint,
		MAX_TOKEN_CHARS,
		false,
	)?;
	validate_nonempty(
		"candidate_fingerprint",
		&report.candidate_fingerprint,
		MAX_TOKEN_CHARS,
		false,
	)?;
	validate_nonempty("executor", &report.executor, MAX_NAME_CHARS, false)?;
	validate_nonempty(
		"harness_version",
		&report.harness_version,
		MAX_NAME_CHARS,
		false,
	)?;
	if let Some(fingerprint) = &report.build_source_fingerprint {
		validate_nonempty(
			"build_source_fingerprint",
			fingerprint,
			MAX_TOKEN_CHARS,
			false,
		)?;
	}
	if let Some(commit) = &report.build_git_commit {
		validate_nonempty("build_git_commit", commit, MAX_TOKEN_CHARS, false)?;
	}
	report.candidate.clone().validate()?;
	let computed_candidate_fingerprint = report
		.candidate
		.fingerprint()
		.map_err(|error| format!("candidate fingerprint: {error}"))?;
	if computed_candidate_fingerprint != report.candidate_fingerprint {
		return Err(format!(
			"candidate_fingerprint `{}` does not match candidate configuration `{}`",
			report.candidate_fingerprint, computed_candidate_fingerprint
		));
	}
	if !(1..=MAX_REPETITIONS).contains(&report.repetitions) {
		return Err(format!("repetitions must be within 1..={MAX_REPETITIONS}"));
	}
	if report.trials.len() > MAX_TRIALS {
		return Err(format!("trials must contain <= {MAX_TRIALS} entries"));
	}

	let summary = &report.summary;
	if summary.planned_trials == 0
		|| !summary
			.planned_trials
			.is_multiple_of(report.repetitions as usize)
	{
		return Err(
			"summary.planned_trials must be a positive multiple of repetitions".to_string(),
		);
	}
	let planned_cases = summary.planned_trials / report.repetitions as usize;
	if !(1..=MAX_CASES).contains(&planned_cases) {
		return Err(format!(
			"summary.planned_trials implies out-of-range case count {planned_cases}"
		));
	}
	if report.trials.len() > summary.planned_trials {
		return Err("trials exceed summary.planned_trials".to_string());
	}
	if summary.completed_trials > report.trials.len()
		|| summary.failed_trials > report.trials.len()
	{
		return Err("completed/failed trial counts exceed the trial list".to_string());
	}
	if summary.verified_trials > summary.completed_trials {
		return Err("verified trials exceed completed trials".to_string());
	}
	if summary.scope_violations > report.trials.len() {
		return Err("scope violations exceed the trial list".to_string());
	}
	if summary.token_reported_trials > summary.completed_trials
		|| summary.cost_reported_trials > summary.completed_trials
	{
		return Err("reported token/cost trials exceed completed trials".to_string());
	}
	validate_cost("summary.total_cost_usd", summary.total_cost_usd, true)?;
	if let Some(cost) = summary.cost_per_verified_patch {
		validate_cost("summary.cost_per_verified_patch", cost, true)?;
	}

	let mut trial_ids = BTreeSet::new();
	let mut case_repetitions = BTreeSet::new();
	for trial in &report.trials {
		trial.validate()?;
		if trial.agent.is_none() {
			return Err(format!("trial `{}` has no agent telemetry", trial.trial_id));
		}
		if trial.command.trim().is_empty() {
			return Err(format!(
				"trial `{}` has no acceptance command",
				trial.trial_id
			));
		}
		if trial.acceptance.initial_exit_code.is_none()
			|| trial.acceptance.final_exit_code.is_none()
		{
			return Err(format!(
				"trial `{}` must record both acceptance exit codes",
				trial.trial_id
			));
		}
		let acceptance = &trial.acceptance;
		if acceptance.initial_passed != (acceptance.initial_exit_code == Some(0)) {
			return Err(format!(
				"trial `{}` initial_passed {} disagrees with initial exit code {:?}",
				trial.trial_id, acceptance.initial_passed, acceptance.initial_exit_code
			));
		}
		if acceptance.final_passed != (acceptance.final_exit_code == Some(0)) {
			return Err(format!(
				"trial `{}` final_passed {} disagrees with final exit code {:?}",
				trial.trial_id, acceptance.final_passed, acceptance.final_exit_code
			));
		}
		if trial.acceptance.initial_passed {
			return Err(format!(
				"trial `{}` reports an initial pass; acceptance was not evaluated before the patch",
				trial.trial_id
			));
		}
		if trial.repetition > report.repetitions {
			return Err(format!(
				"trial `{}` repetition {} exceeds report repetitions {}",
				trial.trial_id, trial.repetition, report.repetitions
			));
		}
		if !trial_ids.insert(trial.trial_id.as_str()) {
			return Err(format!("duplicate trial_id `{}`", trial.trial_id));
		}
		if !case_repetitions.insert((trial.case_id.as_str(), trial.repetition)) {
			return Err(format!(
				"duplicate case/repetition `{}/{}`",
				trial.case_id, trial.repetition
			));
		}
		if !trial.fixture.scope_checked {
			return Err(format!("trial `{}` has no scope check", trial.trial_id));
		}
		if trial.verified {
			let agent_completed = trial.agent.as_ref().is_some_and(|agent| agent.completed());
			if !trial.acceptance.final_passed
				|| !trial.fixture.scope_passed
				|| !agent_completed
			{
				return Err(format!(
					"trial `{}` is verified without final pass, clean scope, and completed agent",
					trial.trial_id
				));
			}
		}
	}
	if report.complete {
		if report.trials.len() != summary.planned_trials {
			return Err(format!(
				"complete report must contain exactly {} trials, found {}",
				summary.planned_trials,
				report.trials.len()
			));
		}
		if case_repetitions.len() != summary.planned_trials {
			return Err(format!(
				"complete report must cover {} unique case/repetition pairs, found {}",
				summary.planned_trials,
				case_repetitions.len()
			));
		}
		let mut repetitions_by_case: BTreeMap<&str, BTreeSet<u32>> = BTreeMap::new();
		for (case_id, repetition) in &case_repetitions {
			repetitions_by_case
				.entry(case_id)
				.or_default()
				.insert(*repetition);
		}
		if repetitions_by_case.len() != planned_cases {
			return Err(format!(
				"complete report must cover {planned_cases} distinct cases, found {}",
				repetitions_by_case.len()
			));
		}
		let expected_repetitions = (1..=report.repetitions).collect::<BTreeSet<u32>>();
		for (case_id, repetitions) in &repetitions_by_case {
			if *repetitions != expected_repetitions {
				return Err(format!(
					"case `{case_id}` must cover repetitions 1..={}, found {:?}",
					report.repetitions, repetitions
				));
			}
		}
	}

	let recomputed = summarize_trials(&report.trials, summary.planned_trials);
	same_count(
		"completed_trials",
		summary.completed_trials,
		recomputed.completed_trials,
	)?;
	same_count(
		"verified_trials",
		summary.verified_trials,
		recomputed.verified_trials,
	)?;
	same_count(
		"failed_trials",
		summary.failed_trials,
		recomputed.failed_trials,
	)?;
	same_count(
		"scope_violations",
		summary.scope_violations,
		recomputed.scope_violations,
	)?;
	same_count(
		"total_tokens",
		summary.total_tokens as usize,
		recomputed.total_tokens as usize,
	)?;
	same_count(
		"token_reported_trials",
		summary.token_reported_trials,
		recomputed.token_reported_trials,
	)?;
	same_cost(
		"total_cost_usd",
		summary.total_cost_usd,
		recomputed.total_cost_usd,
	)?;
	same_count(
		"cost_reported_trials",
		summary.cost_reported_trials,
		recomputed.cost_reported_trials,
	)?;
	same_optional_cost(
		"cost_per_verified_patch",
		summary.cost_per_verified_patch,
		recomputed.cost_per_verified_patch,
	)?;
	if summary.p50_latency_ms != recomputed.p50_latency_ms {
		return Err(format!(
			"summary.p50_latency_ms {:?} != observed {:?}",
			summary.p50_latency_ms, recomputed.p50_latency_ms
		));
	}
	if summary.p95_latency_ms != recomputed.p95_latency_ms {
		return Err(format!(
			"summary.p95_latency_ms {:?} != observed {:?}",
			summary.p95_latency_ms, recomputed.p95_latency_ms
		));
	}
	same_count(
		"total_retries",
		summary.total_retries as usize,
		recomputed.total_retries as usize,
	)?;
	same_count("total_turns", summary.total_turns, recomputed.total_turns)?;
	Ok(())
}

impl LabRunReport {
	pub(crate) fn validate(&self) -> Result<(), String> {
		validate_report(self)
	}
}

// ---------------------------------------------------------------------------
// Parsing entry points (strict, bounded, validated)
// ---------------------------------------------------------------------------
