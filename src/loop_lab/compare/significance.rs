//! Whether a verified-rate change is more than chance.
//!
//! Trials are paired: both runs execute the same case at the same repetition against the same
//! fixture, so this is a matched-pair design and McNemar's exact test is the right one. An
//! unpaired two-proportion test would treat two runs of one fixture as two independent samples
//! and call a difference significant that the pairing alone explains.
//!
//! No normal approximation is used. With a handful of repetitions the exact tail is the only
//! honest one, and it answers 1.0 rather than a made-up number when nothing disagrees.

use super::compat::Grouped;
use crate::loop_lab::model::TrialRecord;

/// The significance level a comparison uses when it is not told otherwise.
pub(crate) const DEFAULT_ALPHA: f64 = 0.05;

/// What the matched pairs of a comparison add up to.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Paired {
	/// Every pair both runs evaluated.
	pub(super) pairs: u64,
	/// Pairs the baseline verified and the candidate did not.
	pub(super) lost: u64,
	/// Pairs the candidate verified and the baseline did not.
	pub(super) gained: u64,
	/// Pairs both sides verified: no information about a change.
	pub(super) both_verified: u64,
	/// Pairs neither side verified: no information about a change.
	pub(super) neither_verified: u64,
}

/// `ln(k!)` for every `k` up to `n`, so one binomial term costs two subtractions.
fn ln_factorials(n: u64) -> Vec<f64> {
	let mut table = Vec::with_capacity(n as usize + 1);
	let mut running = 0.0_f64;
	table.push(0.0);
	for k in 1..=n {
		running += (k as f64).ln();
		table.push(running);
	}
	table
}

/// `P(X <= k)` for `X ~ Binomial(n, 1/2)`, summed in log space so a wide `n` cannot overflow.
fn lower_tail_half(table: &[f64], n: u64, k: u64) -> f64 {
	if k >= n {
		return 1.0;
	}
	let ln_total = n as f64 * std::f64::consts::LN_2;
	let ln_terms: Vec<f64> = (0..=k)
		.map(|i| table[n as usize] - table[i as usize] - table[(n - i) as usize] - ln_total)
		.collect();
	let largest = ln_terms.iter().copied().fold(f64::NEG_INFINITY, f64::max);
	if !largest.is_finite() {
		return 0.0;
	}
	let sum: f64 = ln_terms.iter().map(|term| (term - largest).exp()).sum();
	(largest + sum.ln()).exp().clamp(0.0, 1.0)
}

/// The two-sided exact McNemar p-value for `lost` pairs against `gained` pairs.
///
/// Concordant pairs carry no information about a change and are not counted. With no discordant
/// pair at all there is nothing to test, and the answer is 1.0: not "no effect", but "no
/// evidence", which is what a caller has to be told rather than left to infer from a zero.
pub(super) fn exact_mcnemar_p(lost: u64, gained: u64) -> f64 {
	let n = lost + gained;
	if n == 0 {
		return 1.0;
	}
	let table = ln_factorials(n);
	let tail = lower_tail_half(&table, n, lost.min(gained));
	(2.0 * tail).min(1.0)
}

/// How many matched pairs a set of trials lost, gained, agreed on, and agreed against.
///
/// A pair is matched by repetition; coverage was already checked, so a repetition with no
/// counterpart cannot be here and is skipped rather than guessed at.
pub(super) fn paired_counts(
	baseline: &[&TrialRecord],
	candidate: &[&TrialRecord],
) -> (u64, u64, u64, u64) {
	let (mut lost, mut gained, mut both, mut neither) = (0_u64, 0_u64, 0_u64, 0_u64);
	for baseline_trial in baseline {
		let Some(candidate_trial) = candidate
			.iter()
			.find(|trial| trial.repetition == baseline_trial.repetition)
		else {
			continue;
		};
		match (baseline_trial.verified, candidate_trial.verified) {
			(true, false) => lost += 1,
			(false, true) => gained += 1,
			(true, true) => both += 1,
			(false, false) => neither += 1,
		}
	}
	(lost, gained, both, neither)
}

/// Every matched pair of the whole comparison, added up case by case.
pub(super) fn pair_up(grouped: &Grouped<'_>) -> Paired {
	let mut paired = Paired::default();
	for (case_id, baseline_trials) in &grouped.baseline {
		let candidate_trials = &grouped.candidate[case_id];
		let (lost, gained, both, neither) = paired_counts(baseline_trials, candidate_trials);
		paired.lost += lost;
		paired.gained += gained;
		paired.both_verified += both;
		paired.neither_verified += neither;
	}
	paired.pairs =
		paired.lost + paired.gained + paired.both_verified + paired.neither_verified;
	paired
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn no_disagreement_is_no_evidence_rather_than_no_effect() {
		assert_eq!(exact_mcnemar_p(0, 0), 1.0);
	}

	#[test]
	fn the_exact_tail_matches_the_binomial_it_is_named_for() {
		// One pair out of five disagrees: 2 * P(X <= 1) for X ~ Binomial(5, 1/2) = 2 * 6/32.
		assert!((exact_mcnemar_p(1, 4) - 0.375).abs() < 1e-12);
		assert!(
			(exact_mcnemar_p(4, 1) - 0.375).abs() < 1e-12,
			"the test is two-sided"
		);
		// Ten of ten disagree the same way: 2 * (1/1024).
		assert!((exact_mcnemar_p(10, 0) - 2.0 / 1024.0).abs() < 1e-12);
	}

	#[test]
	fn a_tiny_sample_cannot_be_significant_however_lopsided_it_looks() {
		// Four of four is the most lopsided a sample of four can be, and it is still p = 0.125.
		assert!(exact_mcnemar_p(4, 0) > DEFAULT_ALPHA);
		// The same ratio over twelve pairs is well inside the level.
		assert!(exact_mcnemar_p(12, 0) < DEFAULT_ALPHA);
	}

	#[test]
	fn a_wide_sample_stays_finite() {
		let p = exact_mcnemar_p(320, 320);
		assert!(p.is_finite() && (0.0..=1.0).contains(&p), "{p}");
		assert!((p - 1.0).abs() < 1e-9, "an even split is no evidence: {p}");
	}
}
