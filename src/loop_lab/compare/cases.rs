//! Case by case: the verified rate of each case in the baseline against the candidate, and the
//! cases where the candidate did worse.

use super::compat::Grouped;
use super::{LabCaseComparison, RATE_EPSILON, scope_violations, verified_rate};

/// Compare every case, in case order. A case whose verified rate fell is a new regression: its
/// name joins the returned list and its reason is pushed onto `failures`.
pub(super) fn compare_cases(
	grouped: &Grouped<'_>,
	failures: &mut Vec<String>,
) -> (Vec<LabCaseComparison>, Vec<String>) {
	let mut cases = Vec::with_capacity(grouped.baseline.len());
	let mut new_regressions = Vec::new();
	for (case_id, baseline_trials) in &grouped.baseline {
		let candidate_trials = &grouped.candidate[case_id];
		let baseline_verified = baseline_trials
			.iter()
			.filter(|trial| trial.verified)
			.count();
		let candidate_verified = candidate_trials
			.iter()
			.filter(|trial| trial.verified)
			.count();
		let baseline_rate = verified_rate(baseline_verified, baseline_trials.len());
		let candidate_rate = verified_rate(candidate_verified, candidate_trials.len());
		let regression = candidate_rate + RATE_EPSILON < baseline_rate;
		if regression {
			new_regressions.push((*case_id).to_string());
			failures.push(format!(
				"new regression in case `{case_id}`: verified rate {baseline_rate:.3} -> {candidate_rate:.3}"
			));
		}
		cases.push(LabCaseComparison {
			case_id: (*case_id).to_string(),
			baseline_trials: baseline_trials.len(),
			candidate_trials: candidate_trials.len(),
			baseline_verified,
			candidate_verified,
			baseline_verified_rate: baseline_rate,
			candidate_verified_rate: candidate_rate,
			verified_rate_delta: candidate_rate - baseline_rate,
			baseline_scope_violations: scope_violations(baseline_trials.iter().copied()),
			candidate_scope_violations: scope_violations(candidate_trials.iter().copied()),
			regression,
		});
	}
	new_regressions.sort();
	new_regressions.dedup();
	(cases, new_regressions)
}
