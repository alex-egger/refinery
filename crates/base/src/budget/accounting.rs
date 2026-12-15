//! Cumulative USD/token accounting, session-spend caps, and per-step usage reduction.

use std::sync::{Arc, atomic::Ordering};

use rig::{
	completion::Message,
	message::{AssistantContent, ToolResultContent, UserContent},
};

use crate::usage::TurnUsageSummary;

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

	/// One more model call whose cost the provider never reported.
	pub fn record_unpriced_request(&self) {
		self.session_unpriced.fetch_add(1, Ordering::Relaxed);
	}

	/// How many of this session's model calls carry no price. The session's dollar total is a
	/// sum of reported costs only, so whoever prints it says how many calls it leaves out.
	pub fn session_unpriced_requests(&self) -> u64 {
		self.session_unpriced.load(Ordering::Relaxed)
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

	/// Keep the sentence said once for a run's unpriced calls, until it is shown where the
	/// budget notices are shown.
	pub fn set_unpriced_notice(&self, note: String) {
		if let Ok(mut g) = self.unpriced_notice.write() {
			*g = Some(note);
		}
	}

	/// The unpriced sentence, taken so it is said once.
	pub fn take_unpriced_notice(&self) -> Option<String> {
		self.unpriced_notice.write().ok().and_then(|mut g| g.take())
	}
}

/// Whether a turn's usage names no price: the provider did not report one for the call. Its
/// cost is not zero, it is unknown, which is a different fact and worth keeping distinct.
pub fn unpriced(summary: &TurnUsageSummary) -> bool {
	summary.turn_cost.is_none()
}

/// What is said after a dollar total about the calls it leaves out: `", and 12 calls with no
/// price"`, or nothing when every call in the total was priced. A total with nothing unpriced
/// in it prints exactly as it did before.
pub fn unpriced_note(count: u64) -> String {
	match count {
		0 => String::new(),
		1 => ", and 1 call with no price".to_string(),
		n => format!(", and {n} calls with no price"),
	}
}

/// The same fact, short enough for the status line: `" +12"`, or nothing. The dollars there
/// are the lower bound, and the count is what they leave out.
pub fn unpriced_tag(count: u64) -> String {
	match count {
		0 => String::new(),
		n => format!(" +{n}"),
	}
}

/// Reduce a completed model turn's usage summary to the token and USD deltas to ledger.
pub fn step_usage(summary: &TurnUsageSummary) -> (u64, f64) {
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
pub fn estimate_arc_history_tokens(history: &[Arc<Message>]) -> usize {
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

#[cfg(test)]
mod tests;
