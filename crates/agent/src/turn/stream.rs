//! Streaming `MultiTurnStreamItem` chunk handler and completed tool-batch flusher.
//!
//! Submodules:
//! - [`events`]: the parts of a response as they start, grow and end.
//! - [`tools`]: a tool call leaving, and its result coming back.
//! - [`finish`]: the turn's final response, and what it cost.

use std::time::Instant;

use rig::{
	agent::MultiTurnStreamItem,
	message::{AssistantContent, Message, UserContent},
	streaming::Item,
};

use refinery_base::Result;
use refinery_budget::active_budget;
use refinery_tui::{FrontEnd, LivePart, Verbosity};

use super::ActiveTurn;

mod events;
mod finish;
mod tools;

impl<'a> ActiveTurn<'a> {
	pub(super) fn flush_completed_tool_batch(&mut self) {
		if !self.pending_tool_calls.is_empty() && !self.pending_tool_results.is_empty() {
			let calls: Vec<AssistantContent> = self
				.pending_tool_calls
				.drain(..)
				.map(AssistantContent::ToolCall)
				.collect();
			if let Ok(asst_msg) = serde_json::to_value(&calls).and_then(|v| {
				serde_json::from_value::<Message>(serde_json::json!({
					"role": "assistant",
					"content": v
				}))
			}) {
				self.completed_step_messages.push(asst_msg);
			}

			let results: Vec<UserContent> = self
				.pending_tool_results
				.drain(..)
				.map(UserContent::ToolResult)
				.collect();
			self.completed_step_messages
				.push(Message::User { content: results });
			self.ui.step = self.ui.step.saturating_add(1);
			self.ui.max_steps = active_budget().snapshot().max_turns;
		} else {
			self.pending_tool_calls.clear();
			self.pending_tool_results.clear();
		}
	}

	pub fn flush_live_to_scrollback(
		&mut self,
		tui: &mut dyn FrontEnd,
		verbosity: Verbosity,
	) -> Result<()> {
		let prev = std::mem::replace(&mut self.ui.live, LivePart::None);
		match prev {
			LivePart::None => {}
			LivePart::Reasoning { text } => {
				tui.commit_reasoning(&text, verbosity)?;
			}
			LivePart::Text { markdown } => {
				tui.commit_assistant_markdown(&markdown)?;
			}
			LivePart::ToolArgs { .. } | LivePart::Backoff { .. } => {}
		}
		Ok(())
	}

	/// Start `next` as the live region unless it already is that kind, committing whatever was
	/// there first. `true` when something was committed to the scrollback.
	fn open_live(
		&mut self,
		next: LivePart,
		already: impl Fn(&LivePart) -> bool,
		tui: &mut dyn FrontEnd,
		verbosity: Verbosity,
	) -> Result<bool> {
		if already(&self.ui.live) {
			return Ok(false);
		}
		self.flush_live_to_scrollback(tui, verbosity)?;
		self.ui.live = next;
		Ok(true)
	}

	/// Take one item off the stream. `true` when it put something in the scrollback.
	pub fn handle_stream_item(
		&mut self,
		item: MultiTurnStreamItem,
		tui: &mut dyn FrontEnd,
		verbosity: Verbosity,
		session_cost: &mut f64,
		session_tokens: &mut u64,
		session_cached_tokens: &mut u64,
	) -> Result<bool> {
		self.last_activity_at = Instant::now();
		match item {
			MultiTurnStreamItem::StreamAssistantItem(Item::Event(ev)) => {
				self.on_stream_event(ev, tui, verbosity)
			}
			MultiTurnStreamItem::ToolCall { tool_call, .. } => {
				self.on_tool_call(tool_call, tui, verbosity)
			}
			MultiTurnStreamItem::ToolResult { tool_result, .. } => {
				self.on_tool_result(tool_result, tui, verbosity)
			}
			MultiTurnStreamItem::FinalResponse(response) => self.on_final_response(
				response,
				tui,
				verbosity,
				session_cost,
				session_tokens,
				session_cached_tokens,
			),
			_ => Ok(false),
		}
	}
}
