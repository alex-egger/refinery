//! Streaming `MultiTurnStreamItem` chunk handler and completed tool-batch flusher.

use std::time::Instant;

use rig::{
	agent::MultiTurnStreamItem,
	message::{AssistantContent, Message, UserContent},
	streaming::{Item, PartKind, StreamEvent},
};

use crate::{
	Result,
	loop_v1::{
		budget::active_budget,
		llm_retry::GLOBAL_RATE_PACER,
		model::TurnUsageSummary,
		tui::{ActiveTool, InlineTui, LivePart, Verbosity, format_tool_result_lines},
	},
};

use super::ActiveTurn;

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
		tui: &mut InlineTui,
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

	pub fn handle_stream_item(
		&mut self,
		item: MultiTurnStreamItem,
		tui: &mut InlineTui,
		verbosity: Verbosity,
		session_cost: &mut f64,
		session_tokens: &mut u64,
		session_cached_tokens: &mut u64,
	) -> Result<bool> {
		let mut committed = false;
		self.last_activity_at = Instant::now();
		match item {
			MultiTurnStreamItem::StreamAssistantItem(Item::Event(ev)) => match ev {
				StreamEvent::Start { kind, name, .. } => match kind {
					PartKind::Reasoning => {
						self.flush_completed_tool_batch();
						if !matches!(self.ui.live, LivePart::Reasoning { .. }) {
							self.flush_live_to_scrollback(tui, verbosity)?;
							self.ui.live = LivePart::Reasoning {
								text: String::new(),
							};
							committed = true;
						}
						self.ui.phase = "reasoning".to_string();
					}
					PartKind::Text => {
						self.flush_completed_tool_batch();
						if !matches!(self.ui.live, LivePart::Text { .. }) {
							self.flush_live_to_scrollback(tui, verbosity)?;
							self.ui.live = LivePart::Text {
								markdown: String::new(),
							};
							committed = true;
						}
						self.ui.phase = "responding".to_string();
					}
					PartKind::ToolCall => {
						self.flush_live_to_scrollback(tui, verbosity)?;
						let tool_name = name
							.map(|n| n.as_ref().to_string())
							.unwrap_or_else(|| "tool_call".to_string());
						self.ui.phase = format!("calling {tool_name}");
						self.ui.live = LivePart::ToolArgs {
							name: tool_name,
							json: String::new(),
						};
						committed = true;
					}
					_ => {}
				},
				StreamEvent::Reasoning { text, .. } => {
					if !matches!(self.ui.live, LivePart::Reasoning { .. }) {
						self.flush_live_to_scrollback(tui, verbosity)?;
						self.ui.live = LivePart::Reasoning {
							text: String::new(),
						};
						committed = true;
					}
					self.ui.phase = "reasoning".to_string();
					self.ui.streamed_chars += text.chars().count();
					if let LivePart::Reasoning { text: buf } = &mut self.ui.live {
						buf.push_str(&text);
					}
				}
				StreamEvent::Text { text, .. } => {
					if !matches!(self.ui.live, LivePart::Text { .. }) {
						self.flush_live_to_scrollback(tui, verbosity)?;
						self.ui.live = LivePart::Text {
							markdown: String::new(),
						};
						committed = true;
					}
					self.ui.phase = "responding".to_string();
					self.ui.streamed_chars += text.chars().count();
					self.accumulated_text.push_str(&text);
					if let LivePart::Text { markdown } = &mut self.ui.live {
						markdown.push_str(&text);
					}
				}
				StreamEvent::Arguments { json, .. } => {
					if !matches!(self.ui.live, LivePart::ToolArgs { .. }) {
						self.flush_live_to_scrollback(tui, verbosity)?;
						self.ui.live = LivePart::ToolArgs {
							name: "tool_call".to_string(),
							json: String::new(),
						};
						committed = true;
					}
					self.ui.streamed_chars += json.chars().count();
					if let LivePart::ToolArgs { json: buf, .. } = &mut self.ui.live {
						buf.push_str(&json);
					}
				}
				StreamEvent::End { .. } => {
					if !matches!(self.ui.live, LivePart::ToolArgs { .. }) {
						self.flush_live_to_scrollback(tui, verbosity)?;
						committed = true;
					}
				}
			},
			MultiTurnStreamItem::ToolCall { tool_call, .. } => {
				self.flush_live_to_scrollback(tui, verbosity)?;
				self.ui.live = LivePart::None;
				self.retry_attempt = 0;

				let id_str = format!("{}", tool_call.id);
				let name_str = tool_call.function.name.as_ref().to_string();
				self.ui.phase = format!("running {name_str}");
				self.ui.active_tools.push(ActiveTool {
					id: id_str.clone(),
					name: name_str.clone(),
					started_at: Instant::now(),
				});

				let args_val = serde_json::Value::Object(tool_call.function.arguments.clone());
				self.pending_tool_calls.push(tool_call);
				tui.commit_tool_call(&id_str, &name_str, &args_val, verbosity)?;
				committed = true;
			}
			MultiTurnStreamItem::ToolResult { tool_result, .. } => {
				self.retry_attempt = 0;
				let call_id_str = format!("{}", tool_result.call);
				let name_str = tool_result.name.as_ref().to_string();
				let is_error = tool_result.is_error;

				let elapsed = if let Some(pos) = self
					.ui
					.active_tools
					.iter()
					.position(|t| t.id == call_id_str)
				{
					Some(self.ui.active_tools.remove(pos).started_at.elapsed())
				} else if let Some(pos) =
					self.ui.active_tools.iter().position(|t| t.name == name_str)
				{
					Some(self.ui.active_tools.remove(pos).started_at.elapsed())
				} else {
					None
				};

				let lines = format_tool_result_lines(&tool_result.content);
				self.pending_tool_results.push(tool_result);

				if self.ui.active_tools.is_empty() {
					self.ui.phase = "thinking".to_string();
					self.flush_completed_tool_batch();
				}

				tui.commit_tool_result(&name_str, is_error, elapsed, lines, verbosity)?;
				committed = true;
			}
			MultiTurnStreamItem::FinalResponse(response) => {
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
				let budget_note = budget
					.take_last_exhausted_note()
					.map(|n| format!("budget synthesis: {n}"));

				tui.commit_turn_footer(
					self.ui.started_at.elapsed(),
					summary.input_tokens,
					summary.output_tokens,
					summary.reasoning_tokens,
					summary.total_tokens,
					summary.cached_tokens,
					summary.turn_cost,
					*session_cost,
					budget_note.as_deref(),
				)?;
				GLOBAL_RATE_PACER.note_success();
				self.finished_response = Some(response);
				committed = true;
			}
			_ => {}
		}

		Ok(committed)
	}
}
