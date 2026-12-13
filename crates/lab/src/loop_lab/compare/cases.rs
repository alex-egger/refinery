//! Case by case: the verified rate of each case in the baseline against the candidate, the
//! matched pairs each case lost and gained, and whether a fall is more than chance.

use super::compat::Grouped;
use super::significance::{exact_mcnemar_p, paired_counts};
use super::{LabCaseComparison, RATE_EPSILON, scope_violations, verified_rate};

/// Compare every case, in case order.
///
/// A case whose verified rate fell is an observation and joins `new_regressions`. It fails the
/// comparison only when its matched pairs say the fall is more than chance; otherwise the fall
/// is recorded as a diagnostic, because a rate that dropped on two trials is what chance looks
/// like. Returns the cases, the cases that fell, and the subset whose fall is significant.
pub(super) fn compare_cases(
	grouped: &Grouped<'_>,
	alpha: f64,
	failures: &mut Vec<String>,
	diagnostics: &mut Vec<String>,
) -> (Vec<LabCaseComparison>, Vec<String>, Vec<String>) {
	let mut cases = Vec::with_capacity(grouped.baseline.len());
	let mut new_regressions = Vec::new();
	let mut significant_regressions = Vec::new();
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
		let (lost, gained, _, _) = paired_counts(baseline_trials, candidate_trials);
		let p_value = exact_mcnemar_p(lost, gained);
		let significant = p_value < alpha;
		let regression = candidate_rate + RATE_EPSILON < baseline_rate;
		if regression {
			new_regressions.push((*case_id).to_string());
			if significant {
				significant_regressions.push((*case_id).to_string());
				failures.push(format!(
					"significant regression in case `{case_id}`: verified rate {baseline_rate:.3} -> {candidate_rate:.3}, {lost} pair(s) lost against {gained} gained, exact p = {p_value:.4} < alpha {alpha}"
				));
			} else {
				diagnostics.push(format!(
					"case `{case_id}` verified rate fell {baseline_rate:.3} -> {candidate_rate:.3}, but exact p = {p_value:.4} is not below alpha {alpha}: not evidence of a regression"
				));
			}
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
			baseline_only_verified: lost as usize,
			candidate_only_verified: gained as usize,
			mcnemar_p_value: p_value,
			significant,
			regression,
		});
	}
	new_regressions.sort();
	new_regressions.dedup();
	significant_regressions.sort();
	significant_regressions.dedup();
	(cases, new_regressions, significant_regressions)
}
