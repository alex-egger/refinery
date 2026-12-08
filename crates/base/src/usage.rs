//! The usage a completed turn reports, and how it adds up over a session.

use rig::completion::Usage;
use serde::{Deserialize, Serialize};

/// Extracted token and USD spend metrics for a completed turn.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct TurnUsageSummary {
	pub input_tokens: Option<u64>,
	pub output_tokens: Option<u64>,
	pub reasoning_tokens: Option<u64>,
	pub total_tokens: Option<u64>,
	pub cached_tokens: Option<u64>,
	pub turn_cost: Option<f64>,
}

impl TurnUsageSummary {
	/// Extract usage counters and total cost from a [`rig::completion::Usage`] payload.
	pub fn from_usage(usage: &Usage) -> Self {
		// rig normalises every dialect's cached-prompt count onto one field: OpenAI's
		// `prompt_tokens_details.cached_tokens`, Anthropic's cache reads, Mistral's
		// `num_cached_tokens`, DeepSeek's `prompt_cache_hit_tokens`. The shapes a raw payload
		// used to carry are still read from the serialized value, for a `Usage` that came from
		// somewhere else — but the field is what a live turn reports.
		let cached_tokens = usage.cached_input_tokens.or_else(|| {
			serde_json::to_value(usage).ok().and_then(|val| {
				val.get("cached_tokens")
					.or_else(|| val.get("cache_read_input_tokens"))
					.or_else(|| {
						val.get("prompt_tokens_details")
							.and_then(|d| d.get("cached_tokens"))
					})
					.and_then(|v| v.as_u64())
			})
		});
		Self {
			input_tokens: usage.input_tokens,
			output_tokens: usage.output_tokens,
			reasoning_tokens: usage.reasoning_tokens,
			total_tokens: usage.total_tokens,
			cached_tokens,
			turn_cost: usage.cost.as_ref().map(|c| c.total),
		}
	}

	/// Add this turn's cost and token usage into running session totals.
	pub fn accumulate(&self, session_cost: &mut f64, session_tokens: &mut u64) {
		if let Some(c) = self.turn_cost {
			*session_cost += c;
		}
		if let Some(tot) = self.total_tokens {
			*session_tokens += tot;
		} else {
			*session_tokens +=
				self.input_tokens.unwrap_or(0) + self.output_tokens.unwrap_or(0);
		}
	}

	/// Add this turn's cost, total token usage, and cached token counters into running session totals.
	pub fn accumulate_full(
		&self,
		session_cost: &mut f64,
		session_tokens: &mut u64,
		session_cached_tokens: &mut u64,
	) {
		self.accumulate(session_cost, session_tokens);
		if let Some(c) = self.cached_tokens {
			*session_cached_tokens += c;
		}
	}
}

#[cfg(test)]
mod tests;
