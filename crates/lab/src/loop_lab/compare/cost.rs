//! The cost gate: the honest cost per verified patch on each side, how far the candidate moved
//! from the baseline, and whether it stayed under the ceiling it was given.

use crate::loop_lab::model::{LabRunReport, honest_cost_per_verified};

/// What the cost gate saw: each side's cost per verified patch, the candidate's change as a
/// percent of the baseline, and the gate's verdict.
pub(super) struct CostGate {
	pub(super) baseline_cost_per_verified: Option<f64>,
	pub(super) candidate_cost_per_verified: Option<f64>,
	pub(super) cost_delta_percent: Option<f64>,
	pub(super) status: String,
}

/// Run the cost gate. It fails closed: a gate that was asked for but cannot be evaluated, because
/// either side lacks provider-reported cost for every completed trial, is a failure, not a pass.
pub(super) fn cost_gate(
	baseline: &LabRunReport,
	candidate: &LabRunReport,
	max_cost_increase_percent: Option<f64>,
	failures: &mut Vec<String>,
) -> CostGate {
	let baseline_cost_per_verified = honest_cost_per_verified(&baseline.trials);
	let candidate_cost_per_verified = honest_cost_per_verified(&candidate.trials);
	let mut cost_delta_percent = None;
	if let Some(baseline_cost) = baseline_cost_per_verified
		&& let Some(candidate_cost) = candidate_cost_per_verified
		&& baseline_cost > 0.0
	{
		cost_delta_percent = Some((candidate_cost - baseline_cost) / baseline_cost * 100.0);
	}
	let status = match max_cost_increase_percent {
		None => "not_enforced".to_string(),
		Some(limit) => match (baseline_cost_per_verified, candidate_cost_per_verified) {
			(Some(baseline_cost), Some(candidate_cost)) => {
				let ceiling = baseline_cost * (1.0 + limit / 100.0);
				if candidate_cost > ceiling {
					failures.push(format!(
						"cost per verified patch {candidate_cost:.6} exceeds baseline {baseline_cost:.6} by more than {limit}%"
					));
					"failed".to_string()
				} else {
					"passed".to_string()
				}
			}
			_ => {
				failures.push(
					"cost gate fail-closed: baseline or candidate lacks provider-reported cost for every completed trial"
						.to_string(),
				);
				"unavailable".to_string()
			}
		},
	};
	CostGate {
		baseline_cost_per_verified,
		candidate_cost_per_verified,
		cost_delta_percent,
		status,
	}
}
