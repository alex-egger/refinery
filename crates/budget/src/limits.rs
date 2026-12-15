//! Per-run limit resolution, step telemetry, and user-facing limit parsing.

/// Resolved per-run limits evaluated by [`super::BudgetEnforcementHook`].
use refinery_base::Error;

#[derive(Debug, Clone)]
pub struct SubagentRunLimits {
	pub max_turns: usize,
	pub max_tokens: Option<u64>,
	pub max_cost_usd: Option<f64>,
}

/// Per-step telemetry emitted when a hooked run completes a model turn or hits a budget cap.
#[derive(Debug, Clone)]
pub enum BudgetStepEvent {
	TurnFinished {
		turn: usize,
		max_turns: usize,
		usage: refinery_base::TurnUsageSummary,
	},
	BudgetTriggered {
		reason: String,
		soft_landing: bool,
	},
	/// The witness said something: a nudge it injected, or an abort it asked for, as the run's
	/// telemetry carries it for the lead's status read.
	Witness {
		verdict: String,
	},
}

/// Parse a turn-count argument (`1..=ceiling`).
pub fn parse_turn_limit(raw: &str, ceiling: usize) -> Result<usize, Error> {
	let cleaned = raw.trim().replace(['_', ','], "");
	let n: usize = cleaned.parse().map_err(|_| {
		format!("invalid turn count '{raw}' (expected integer in 1..={ceiling})")
	})?;
	if n == 0 || n > ceiling {
		return Err(format!("turn limit must be between 1 and {ceiling} (got {n})").into());
	}
	Ok(n)
}

/// Parse a token budget argument supporting `k`/`m` suffixes (`250k`, `1.5m`) or `off`/`unlimited`.
pub fn parse_token_budget(raw: &str) -> Result<Option<u64>, Error> {
	let trimmed = raw.trim().to_ascii_lowercase().replace(['_', ','], "");
	if matches!(
		trimmed.as_str(),
		"off" | "none" | "unlimited" | "inf" | "0" | "clear"
	) {
		return Ok(None);
	}
	let (num_str, mult) = if let Some(s) = trimmed.strip_suffix('m') {
		(s.trim(), 1_000_000.0)
	} else if let Some(s) = trimmed.strip_suffix('k') {
		(s.trim(), 1_000.0)
	} else {
		(trimmed.as_str(), 1.0)
	};
	let val: f64 = num_str.parse().map_err(|_| {
		format!(
			"invalid token budget '{raw}' (expected e.g. `250k`, `1m`, `500000`, or `off`)"
		)
	})?;
	if !val.is_finite() || val <= 0.0 {
		return Err("token budget must be positive (or `off`)".into());
	}
	Ok(Some((val * mult).round() as u64))
}

/// Parse a USD spend budget argument (`$2.50`, `0.75`, or `off`/`unlimited`).
pub fn parse_usd_budget(raw: &str) -> Result<Option<f64>, Error> {
	let trimmed = raw.trim().to_ascii_lowercase();
	let stripped = trimmed.strip_prefix('$').unwrap_or(&trimmed).trim();
	if matches!(
		stripped,
		"off" | "none" | "unlimited" | "inf" | "0" | "0.0" | "0.00" | "clear"
	) {
		return Ok(None);
	}
	let val: f64 = stripped.parse().map_err(|_| {
		format!("invalid USD budget '{raw}' (expected e.g. `2.50`, `$10`, or `off`)")
	})?;
	if !val.is_finite() || val <= 0.0 {
		return Err("USD budget must be greater than 0 (or `off`)".into());
	}
	Ok(Some(val))
}
