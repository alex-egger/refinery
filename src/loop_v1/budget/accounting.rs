//! Cumulative USD/token accounting, session-spend caps, and per-step usage reduction.

use std::sync::{Arc, atomic::Ordering};

use rig::{
	completion::Message,
	message::{AssistantContent, ToolResultContent, UserContent},
};

use crate::loop_v1::model::TurnUsageSummary;

use super::config::SharedBudget;

impl SharedBudget {
	pub fn session_cost_usd(&self) -> f64 {
		f64::from_bits(self.session_cost_bits.load(Ordering::Relaxed))
	}

	pub fn session_tokens(&self) -> u64 {
		self.session_tokens.load(Ordering::Relaxed)
	}

	pub fn record_spend(&self, delta_cost_usd: f64, delta_tokens: u64) {
		if delta_tokens > 0 {
			self.session_tokens
				.fetch_add(delta_tokens, Ordering::Relaxed);
		}
		if delta_cost_usd.is_finite() && delta_cost_usd > 0.0 {
			let mut current = self.session_cost_bits.load(Ordering::Relaxed);
			loop {
				let next = (f64::from_bits(current) + delta_cost_usd).to_bits();
				match self.session_cost_bits.compare_exchange_weak(
					current,
					next,
					Ordering::SeqCst,
					Ordering::Relaxed,
				) {
					Ok(_) => break,
					Err(actual) => current = actual,
				}
			}
		}
	}

	/// Check whether cumulative session spend has already reached `max_session_cost_usd`.
	pub fn session_cap_exceeded(&self) -> Option<(f64, f64)> {
		let cap = self.snapshot().max_session_cost_usd?;
		let spent = self.session_cost_usd();
		(spent >= cap).then_some((spent, cap))
	}

	pub fn set_last_exhausted_note(&self, note: String) {
		if let Ok(mut g) = self.last_exhausted_note.write() {
			*g = Some(note);
		}
	}
	pub fn last_exhausted_note(&self) -> Option<String> {
		self.last_exhausted_note.read().ok().and_then(|g| g.clone())
	}

	pub fn take_last_exhausted_note(&self) -> Option<String> {
		self.last_exhausted_note
			.write()
			.ok()
			.and_then(|mut g| g.take())
	}
}

/// Reduce a completed model turn's usage summary to the token and USD deltas to ledger.
pub(super) fn step_usage(summary: &TurnUsageSummary) -> (u64, f64) {
	let step_tokens = summary
		.total_tokens
		.or_else(|| match (summary.input_tokens, summary.output_tokens) {
			(Some(i), Some(o)) => Some(i + o),
			(Some(i), None) => Some(i),
			(None, Some(o)) => Some(o),
			(None, None) => None,
		})
		.unwrap_or(0);
	let step_cost = summary.turn_cost.unwrap_or(0.0);
	(step_tokens, step_cost)
}

/// Rough character/4 estimate of an Arc-backed chat history's token footprint.
pub(super) fn estimate_arc_history_tokens(history: &[Arc<Message>]) -> usize {
	let mut chars = 0usize;
	for msg in history {
		match msg.as_ref() {
			Message::User { content } => {
				for item in content {
					match item {
						UserContent::Text(t) => chars = chars.saturating_add(t.text.len()),
						UserContent::ToolResult(tr) => {
							for c in &tr.content {
								if let ToolResultContent::Text(t) = c {
									chars = chars.saturating_add(t.text.len());
								}
							}
						}
						_ => {}
					}
				}
			}
			Message::Assistant(asst) => {
				for item in &asst.content {
					match item {
						AssistantContent::Text(t) => {
							chars = chars.saturating_add(t.text.len())
						}
						AssistantContent::ToolCall(tc) => {
							chars = chars.saturating_add(tc.function.name.len());
							chars = chars.saturating_add(
								serde_json::to_string(&tc.function.arguments)
									.map(|s| s.len())
									.unwrap_or(0),
							);
						}
						_ => {}
					}
				}
			}
			Message::System { content: sys } => {
				chars = chars.saturating_add(sys.len());
			}
		}
	}
	chars / 4
}
