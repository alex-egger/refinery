//! What makes two reports comparable at all: the checks that reject a pair outright, and both
//! reports' trials grouped by case once those checks have passed.

use std::collections::{BTreeMap, BTreeSet};

use super::{
	CompareOptions, check_cross_fixture_identity, check_internal_fixture_identity,
	group_by_case,
};
use crate::loop_lab::model::{LAB_SCHEMA_VERSION, LabRunReport, TrialRecord, validate_report};
use refinery_base::Error;
use refinery_base::error::Context as _;

/// Both reports' trials grouped by case, in case order, once they are known to be comparable.
pub(super) struct Grouped<'a> {
	pub(super) baseline: BTreeMap<&'a str, Vec<&'a TrialRecord>>,
	pub(super) candidate: BTreeMap<&'a str, Vec<&'a TrialRecord>>,
}

/// Reject any pair that cannot be compared: a report that does not validate, one that is not
/// complete or was run on a changed host, a suite, executor or repetition count that differs,
/// coverage that differs case by case or repetition by repetition, or fixtures that drifted
/// either inside one run or between the two.
pub(super) fn check_compatible<'a>(
	baseline: &'a LabRunReport,
	candidate: &'a LabRunReport,
	options: CompareOptions,
) -> Result<Grouped<'a>, Error> {
	validate_report(baseline).context("invalid baseline report")?;
	validate_report(candidate).context("invalid candidate report")?;
	if baseline.schema_version != LAB_SCHEMA_VERSION
		|| candidate.schema_version != LAB_SCHEMA_VERSION
	{
		return Err(
			format!("both reports must use schema_version {LAB_SCHEMA_VERSION}").into(),
		);
	}
	if !baseline.complete || !candidate.complete {
		return Err("both reports must be complete before comparison".into());
	}
	if !baseline.host_unchanged || !candidate.host_unchanged {
		return Err("both reports require host_unchanged=true".into());
	}
	if baseline.suite_fingerprint != candidate.suite_fingerprint {
		return Err(format!(
			"suite fingerprint mismatch: baseline `{}` != candidate `{}`",
			baseline.suite_fingerprint, candidate.suite_fingerprint
		)
		.into());
	}
	if baseline.suite_name != candidate.suite_name {
		return Err(format!(
			"suite name mismatch: baseline `{}` != candidate `{}`",
			baseline.suite_name, candidate.suite_name
		)
		.into());
	}
	if baseline.executor != candidate.executor {
		return Err(format!(
			"executor mismatch: baseline `{}` != candidate `{}`",
			baseline.executor, candidate.executor
		)
		.into());
	}
	if baseline.repetitions != candidate.repetitions {
		return Err(format!(
			"repetitions mismatch: baseline {} != candidate {}",
			baseline.repetitions, candidate.repetitions
		)
		.into());
	}
	if let Some(limit) = options.max_cost_increase_percent
		&& (!limit.is_finite() || limit < 0.0)
	{
		return Err("max_cost_increase_percent must be finite and nonnegative".into());
	}
	if !options.alpha.is_finite() || options.alpha <= 0.0 || options.alpha > 1.0 {
		return Err("alpha must be finite and within (0, 1]".into());
	}
	// Two runs of the same configuration measure only run-to-run noise. Reporting that as a
	// candidate result is the failure this whole gate exists to prevent, so it is refused here
	// rather than turned into a number nobody can act on.
	if baseline.candidate_fingerprint == candidate.candidate_fingerprint {
		return Err(format!(
			"both reports use candidate fingerprint `{}`: nothing was changed between them, so there is no delta to attribute",
			baseline.candidate_fingerprint
		).into());
	}

	let grouped = Grouped {
		baseline: group_by_case(baseline),
		candidate: group_by_case(candidate),
	};
	let baseline_keys = grouped.baseline.keys().copied().collect::<BTreeSet<_>>();
	let candidate_keys = grouped.candidate.keys().copied().collect::<BTreeSet<_>>();
	if baseline_keys != candidate_keys {
		return Err(format!(
			"case coverage mismatch: baseline [{:?}] != candidate [{:?}]",
			baseline_keys.iter().copied().collect::<Vec<_>>(),
			candidate_keys.iter().copied().collect::<Vec<_>>()
		)
		.into());
	}
	// The key sets are equal from here on, so both maps answer for every case.
	for (case_id, baseline_trials) in &grouped.baseline {
		let candidate_trials = &grouped.candidate[case_id];
		if baseline_trials.len() != candidate_trials.len() {
			return Err(format!(
				"case `{case_id}` trial count mismatch: baseline {} != candidate {}",
				baseline_trials.len(),
				candidate_trials.len()
			)
			.into());
		}
	}
	let repetitions = |trials: &[&TrialRecord]| {
		trials
			.iter()
			.map(|trial| trial.repetition)
			.collect::<BTreeSet<_>>()
	};
	for (case_id, baseline_trials) in &grouped.baseline {
		let candidate_trials = &grouped.candidate[case_id];
		let baseline_repetitions = repetitions(baseline_trials);
		let candidate_repetitions = repetitions(candidate_trials);
		if baseline_repetitions != candidate_repetitions {
			return Err(format!(
				"case `{case_id}` repetition coverage mismatch: baseline {baseline_repetitions:?} != candidate {candidate_repetitions:?}"
			).into());
		}
	}
	check_internal_fixture_identity("baseline", &grouped.baseline)?;
	check_internal_fixture_identity("candidate", &grouped.candidate)?;
	check_cross_fixture_identity(&grouped.baseline, &grouped.candidate)?;

	Ok(grouped)
}
