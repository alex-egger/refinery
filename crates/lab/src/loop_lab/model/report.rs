//! Aggregate run summary and report validation, recomputed honestly from the trials.

use serde::{Deserialize, Serialize};

use super::suite::{CandidateConfig, LabSuite};
use super::trial::TrialRecord;
use super::{DEFAULT_EXECUTOR, DEFAULT_HARNESS_VERSION};

mod checks;

pub(crate) use checks::validate_report;
use refinery_base::Error;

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
		let Some(agent) = trial.agent.as_ref() else {
			continue;
		};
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

fn same_count(field: &str, stored: usize, observed: usize) -> Result<(), Error> {
	if stored == observed {
		Ok(())
	} else {
		Err(format!("summary.{field} {stored} != observed {observed}").into())
	}
}

fn same_cost(field: &str, stored: f64, observed: f64) -> Result<(), Error> {
	let tolerance = 1e-9 * (1.0 + stored.abs().max(observed.abs()));
	if (stored - observed).abs() <= tolerance {
		Ok(())
	} else {
		Err(format!("summary.{field} {stored} != observed {observed}").into())
	}
}

fn same_optional_cost(
	field: &str,
	stored: Option<f64>,
	observed: Option<f64>,
) -> Result<(), Error> {
	match (stored, observed) {
		(Some(stored), Some(observed)) => same_cost(field, stored, observed),
		(None, None) => Ok(()),
		_ => Err(format!("summary.{field} {stored:?} != observed {observed:?}").into()),
	}
}

impl LabRunReport {
	pub(crate) fn validate(&self) -> Result<(), Error> {
		validate_report(self)
	}
}

// ---------------------------------------------------------------------------
// Parsing entry points (strict, bounded, validated)
// ---------------------------------------------------------------------------
