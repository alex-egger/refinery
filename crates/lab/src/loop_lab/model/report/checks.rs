//! The checks a stored report has to pass: its header, the bounds its summary claims, every
//! trial it carries, the grid a complete report must cover, and a summary that must match an
//! independent recomputation from those trials.

use std::collections::{BTreeMap, BTreeSet};

use super::super::trial::TrialRecord;
use super::super::validate::{validate_cost, validate_nonempty};
use super::super::{
	LAB_SCHEMA_VERSION, MAX_CASES, MAX_NAME_CHARS, MAX_REPETITIONS, MAX_TOKEN_CHARS,
	MAX_TRIALS,
};
use super::{LabRunReport, same_cost, same_count, same_optional_cost, summarize_trials};
use refinery_base::Error;
use refinery_base::error::Context as _;

/// Validate a report's internal consistency. Every trial must record an actually executed
/// acceptance evaluation (argv, both exit codes agreeing with their pass booleans, agent
/// telemetry) so a run with zero verified patches cannot hide unexecuted fixtures. Scope is
/// checked on every trial, verified patches must have failed before the patch, passed after it,
/// stayed in scope, and have a completed agent (with `structured_status = "complete"` when
/// supplied). The candidate fingerprint must match the embedded configuration, complete reports
/// must cover the full planned case/repetition grid, and stored summary metrics must match an
/// independent recomputation from trials.
pub(crate) fn validate_report(report: &LabRunReport) -> Result<(), Error> {
	validate_header(report)?;
	let planned_cases = validate_summary_bounds(report)?;
	let case_repetitions = validate_trials(report)?;
	if report.complete {
		validate_complete_coverage(report, &case_repetitions, planned_cases)?;
	}
	validate_summary_matches_trials(report)
}

/// What the report says about itself: its schema, its names and fingerprints, the candidate it
/// embeds, and the size of the run it describes.
fn validate_header(report: &LabRunReport) -> Result<(), Error> {
	if report.schema_version != LAB_SCHEMA_VERSION {
		return Err(format!(
			"unsupported LabRunReport schema_version {}; expected {LAB_SCHEMA_VERSION}",
			report.schema_version
		)
		.into());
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
		.context("candidate fingerprint")?;
	if computed_candidate_fingerprint != report.candidate_fingerprint {
		return Err(format!(
			"candidate_fingerprint `{}` does not match candidate configuration `{}`",
			report.candidate_fingerprint, computed_candidate_fingerprint
		)
		.into());
	}
	if !(1..=MAX_REPETITIONS).contains(&report.repetitions) {
		return Err(format!("repetitions must be within 1..={MAX_REPETITIONS}").into());
	}
	if report.trials.len() > MAX_TRIALS {
		return Err(format!("trials must contain <= {MAX_TRIALS} entries").into());
	}
	Ok(())
}

/// The counts the summary claims must be possible for the trials that are there, and its costs
/// must be numbers a run could have spent. Returns the case count the plan implies.
fn validate_summary_bounds(report: &LabRunReport) -> Result<usize, Error> {
	let summary = &report.summary;
	if summary.planned_trials == 0
		|| !summary
			.planned_trials
			.is_multiple_of(report.repetitions as usize)
	{
		return Err(
			"summary.planned_trials must be a positive multiple of repetitions".into(),
		);
	}
	let planned_cases = summary.planned_trials / report.repetitions as usize;
	if !(1..=MAX_CASES).contains(&planned_cases) {
		return Err(format!(
			"summary.planned_trials implies out-of-range case count {planned_cases}"
		)
		.into());
	}
	if report.trials.len() > summary.planned_trials {
		return Err("trials exceed summary.planned_trials".into());
	}
	if summary.completed_trials > report.trials.len()
		|| summary.failed_trials > report.trials.len()
	{
		return Err("completed/failed trial counts exceed the trial list".into());
	}
	if summary.verified_trials > summary.completed_trials {
		return Err("verified trials exceed completed trials".into());
	}
	if summary.scope_violations > report.trials.len() {
		return Err("scope violations exceed the trial list".into());
	}
	if summary.token_reported_trials > summary.completed_trials
		|| summary.cost_reported_trials > summary.completed_trials
	{
		return Err("reported token/cost trials exceed completed trials".into());
	}
	validate_cost("summary.total_cost_usd", summary.total_cost_usd, true)?;
	if let Some(cost) = summary.cost_per_verified_patch {
		validate_cost("summary.cost_per_verified_patch", cost, true)?;
	}
	Ok(planned_cases)
}

/// Every trial the report carries, checked one by one and against the others: no two may share
/// an id or a case/repetition pair. Returns the pairs that are present.
fn validate_trials(report: &LabRunReport) -> Result<BTreeSet<(&str, u32)>, Error> {
	let mut trial_ids = BTreeSet::new();
	let mut case_repetitions = BTreeSet::new();
	for trial in &report.trials {
		trial.validate()?;
		validate_trial_execution(trial)?;
		validate_trial_acceptance(trial)?;
		if trial.repetition > report.repetitions {
			return Err(format!(
				"trial `{}` repetition {} exceeds report repetitions {}",
				trial.trial_id, trial.repetition, report.repetitions
			)
			.into());
		}
		if !trial_ids.insert(trial.trial_id.as_str()) {
			return Err(format!("duplicate trial_id `{}`", trial.trial_id).into());
		}
		if !case_repetitions.insert((trial.case_id.as_str(), trial.repetition)) {
			return Err(format!(
				"duplicate case/repetition `{}/{}`",
				trial.case_id, trial.repetition
			)
			.into());
		}
		if !trial.fixture.scope_checked {
			return Err(format!("trial `{}` has no scope check", trial.trial_id).into());
		}
		if trial.verified {
			validate_verified_trial(trial)?;
		}
	}
	Ok(case_repetitions)
}

/// A trial must carry the telemetry of an agent that ran, and the command and both exit codes
/// of an acceptance evaluation that was actually executed.
fn validate_trial_execution(trial: &TrialRecord) -> Result<(), Error> {
	if trial.agent.is_none() {
		return Err(format!("trial `{}` has no agent telemetry", trial.trial_id).into());
	}
	if trial.command.trim().is_empty() {
		return Err(format!("trial `{}` has no acceptance command", trial.trial_id).into());
	}
	if trial.acceptance.initial_exit_code.is_none()
		|| trial.acceptance.final_exit_code.is_none()
	{
		return Err(format!(
			"trial `{}` must record both acceptance exit codes",
			trial.trial_id
		)
		.into());
	}
	if trial.acceptance.held_out_initial_exit_code.is_none()
		|| trial.acceptance.held_out_exit_code.is_none()
	{
		return Err(format!(
			"trial `{}` must record both held-out acceptance exit codes",
			trial.trial_id
		)
		.into());
	}
	if trial.acceptance.held_out_command.trim().is_empty() {
		return Err(format!(
			"trial `{}` has no held-out acceptance command",
			trial.trial_id
		)
		.into());
	}
	Ok(())
}

/// Each pass boolean must agree with the exit code beside it, and the fixture must have failed
/// before the patch: a run that passed from the start verified nothing.
fn validate_trial_acceptance(trial: &TrialRecord) -> Result<(), Error> {
	let acceptance = &trial.acceptance;
	if acceptance.initial_passed != (acceptance.initial_exit_code == Some(0)) {
		return Err(format!(
			"trial `{}` initial_passed {} disagrees with initial exit code {:?}",
			trial.trial_id, acceptance.initial_passed, acceptance.initial_exit_code
		)
		.into());
	}
	if acceptance.final_passed != (acceptance.final_exit_code == Some(0)) {
		return Err(format!(
			"trial `{}` final_passed {} disagrees with final exit code {:?}",
			trial.trial_id, acceptance.final_passed, acceptance.final_exit_code
		)
		.into());
	}
	if trial.acceptance.initial_passed {
		return Err(format!(
			"trial `{}` reports an initial pass; acceptance was not evaluated before the patch",
			trial.trial_id
		)
		.into());
	}
	let held_out = &trial.acceptance;
	if held_out.held_out_initial_passed != (held_out.held_out_initial_exit_code == Some(0)) {
		return Err(format!(
			"trial `{}` held_out_initial_passed {} disagrees with held-out initial exit code {:?}",
			trial.trial_id,
			held_out.held_out_initial_passed,
			held_out.held_out_initial_exit_code
		)
		.into());
	}
	if held_out.held_out_passed != (held_out.held_out_exit_code == Some(0)) {
		return Err(format!(
			"trial `{}` held_out_passed {} disagrees with held-out exit code {:?}",
			trial.trial_id, held_out.held_out_passed, held_out.held_out_exit_code
		)
		.into());
	}
	if held_out.held_out_initial_passed {
		return Err(format!(
			"trial `{}` reports a held-out initial pass; a held-out test that passed before the patch certifies nothing",
			trial.trial_id
		).into());
	}
	Ok(())
}

/// A verified patch must have passed after it on the test the agent was shown and on the one
/// it was not, stayed in scope, and come from a completed agent.
fn validate_verified_trial(trial: &TrialRecord) -> Result<(), Error> {
	let agent_completed = trial.agent.as_ref().is_some_and(|agent| agent.completed());
	if !trial.acceptance.final_passed
		|| !trial.acceptance.held_out_passed
		|| !trial.fixture.scope_passed
		|| !agent_completed
	{
		return Err(format!(
			"trial `{}` is verified without final pass, held-out pass, clean scope, and completed agent",
			trial.trial_id
		).into());
	}
	Ok(())
}

/// A report that calls itself complete must carry the whole planned grid: every case, each of
/// its repetitions, exactly once.
fn validate_complete_coverage(
	report: &LabRunReport,
	case_repetitions: &BTreeSet<(&str, u32)>,
	planned_cases: usize,
) -> Result<(), Error> {
	let summary = &report.summary;
	if report.trials.len() != summary.planned_trials {
		return Err(format!(
			"complete report must contain exactly {} trials, found {}",
			summary.planned_trials,
			report.trials.len()
		)
		.into());
	}
	if case_repetitions.len() != summary.planned_trials {
		return Err(format!(
			"complete report must cover {} unique case/repetition pairs, found {}",
			summary.planned_trials,
			case_repetitions.len()
		)
		.into());
	}
	let mut repetitions_by_case: BTreeMap<&str, BTreeSet<u32>> = BTreeMap::new();
	for (case_id, repetition) in case_repetitions {
		repetitions_by_case
			.entry(case_id)
			.or_default()
			.insert(*repetition);
	}
	if repetitions_by_case.len() != planned_cases {
		return Err(format!(
			"complete report must cover {planned_cases} distinct cases, found {}",
			repetitions_by_case.len()
		)
		.into());
	}
	let expected_repetitions = (1..=report.repetitions).collect::<BTreeSet<u32>>();
	for (case_id, repetitions) in &repetitions_by_case {
		if *repetitions != expected_repetitions {
			return Err(format!(
				"case `{case_id}` must cover repetitions 1..={}, found {:?}",
				report.repetitions, repetitions
			)
			.into());
		}
	}
	Ok(())
}

/// The stored summary must equal the one the trials add up to, field by field, so a report
/// cannot claim a cheaper or faster run than it recorded.
fn validate_summary_matches_trials(report: &LabRunReport) -> Result<(), Error> {
	let summary = &report.summary;
	let recomputed = summarize_trials(&report.trials, summary.planned_trials);
	for (field, stored, observed) in [
		(
			"completed_trials",
			summary.completed_trials,
			recomputed.completed_trials,
		),
		(
			"verified_trials",
			summary.verified_trials,
			recomputed.verified_trials,
		),
		(
			"failed_trials",
			summary.failed_trials,
			recomputed.failed_trials,
		),
		(
			"scope_violations",
			summary.scope_violations,
			recomputed.scope_violations,
		),
		(
			"total_tokens",
			summary.total_tokens as usize,
			recomputed.total_tokens as usize,
		),
		(
			"token_reported_trials",
			summary.token_reported_trials,
			recomputed.token_reported_trials,
		),
	] {
		same_count(field, stored, observed)?;
	}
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
		)
		.into());
	}
	if summary.p95_latency_ms != recomputed.p95_latency_ms {
		return Err(format!(
			"summary.p95_latency_ms {:?} != observed {:?}",
			summary.p95_latency_ms, recomputed.p95_latency_ms
		)
		.into());
	}
	same_count(
		"total_retries",
		summary.total_retries as usize,
		recomputed.total_retries as usize,
	)?;
	same_count("total_turns", summary.total_turns, recomputed.total_turns)?;
	Ok(())
}
