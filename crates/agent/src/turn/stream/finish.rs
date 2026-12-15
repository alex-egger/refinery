//! The turn's final response: what it cost, what the budget says about it, and the footer.

use rig::run::PromptResponse;

use crate::turn::ActiveTurn;
use refinery_base::TurnUsageSummary;
use refinery_base::{Result, llm_retry::GLOBAL_RATE_PACER};
use refinery_budget::active_budget;
use refinery_tui::{FrontEnd, TurnFooter, Verbosity};

impl<'a> ActiveTurn<'a> {
	/// The model finished the turn: charge the session, close the footer, and keep the response.
	pub(super) fn on_final_response(
		&mut self,
		response: PromptResponse,
		tui: &mut dyn FrontEnd,
		verbosity: Verbosity,
		session_cost: &mut f64,
		session_tokens: &mut u64,
		session_cached_tokens: &mut u64,
	) -> Result<bool> {
		self.flush_live_to_scrollback(tui, verbosity)?;
		self.retry_attempt = 0;

		let summary = TurnUsageSummary::from_usage(&response.usage);
		let prev_tokens = *session_tokens;
		let prev_cost = *session_cost;
		summary.accumulate_full(session_cost, session_tokens, session_cached_tokens);
		let budget = active_budget();
		budget.record_spend(
			(*session_cost - prev_cost).max(0.0),
			session_tokens.saturating_sub(prev_tokens),
		);
		// The exhaustion note explains the synthesis step; the unpriced one says the dollars
		// leave calls out. Either may stand alone, and both fit on the one notice line.
		let exhausted = budget
			.take_last_exhausted_note()
			.map(|n| format!("budget synthesis: {n}"));
		let unpriced = budget.take_unpriced_notice();
		let budget_note = match (exhausted, unpriced) {
			(Some(exhausted), Some(unpriced)) => Some(format!("{exhausted} · {unpriced}")),
			(Some(exhausted), None) => Some(exhausted),
			(None, unpriced) => unpriced,
		};

		tui.commit_turn_footer(TurnFooter {
			elapsed: self.ui.started_at.elapsed(),
			input_tokens: summary.input_tokens,
			output_tokens: summary.output_tokens,
			reasoning_tokens: summary.reasoning_tokens,
			total_tokens: summary.total_tokens,
			cached_tokens: summary.cached_tokens,
			turn_cost: summary.turn_cost,
			note: budget_note.as_deref(),
		})?;
		GLOBAL_RATE_PACER.note_success();
		self.finished_response = Some(response);
		Ok(true)
	}
}
