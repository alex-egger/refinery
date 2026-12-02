//! Streaming multi-turn state machine with `429` rate-limit backoff and step recovery.
//!
//! Submodules:
//! - [`stream`]: Streaming `MultiTurnStreamItem` chunk handler and completed tool-batch flusher.

mod stream;

use std::{
	pin::Pin,
	time::{Duration, Instant},
};

use futures::{Stream, StreamExt};
use ratatui::{
	style::{Modifier, Style},
	text::{Line, Span},
};
use rig::{
	Agent,
	agent::MultiTurnStreamItem,
	message::{Message, ToolCall, ToolResult},
	run::PromptResponse,
};
use tokio::time::{self, Sleep};

use crate::{
	Result,
	loop_v1::{
		llm_retry::{
			ClassifiedLlmError, GLOBAL_RATE_PACER, LlmErrorKind, classify_llm_error,
			compute_backoff_delay,
		},
		tui::{
			InlineTui, LivePart, TurnUiState, Verbosity,
			theme::{ACCENT_WARN, TEXT_BODY, TEXT_DIM},
		},
	},
};

pub(super) type AgentStream<'a> =
	Pin<Box<dyn Stream<Item = Result<MultiTurnStreamItem>> + Send + 'a>>;

pub(super) enum StreamErrorDisposition {
	BackingOff,
	Fatal(String),
}

/// Maximum time an LLM HTTP/SSE stream may stay completely silent (while no local/MCP
/// tools are running) before being treated as a stalled connection and retried.
const STREAM_IDLE_TIMEOUT: Duration = Duration::from_secs(90);

struct PendingBackoff {
	sleep: Pin<Box<Sleep>>,
	wake_at: Instant,
	total_delay: Duration,
	attempt: u32,
	max_attempts: u32,
	label: String,
	provider: Option<String>,
	summary: String,
}

pub(super) struct ActiveTurn<'a> {
	agent: &'a Agent,
	pub user_prompt: String,
	base_history: Vec<Message>,
	completed_step_messages: Vec<Message>,
	pending_tool_calls: Vec<ToolCall>,
	pending_tool_results: Vec<ToolResult>,
	retry_attempt: u32,
	retry_sleep: Option<PendingBackoff>,
	last_activity_at: Instant,
	pub stream: Option<AgentStream<'a>>,
	pub ui: TurnUiState,
	pub accumulated_text: String,
	pub finished_response: Option<PromptResponse>,
}

impl<'a> ActiveTurn<'a> {
	pub fn start(
		agent: &'a Agent,
		tui: &mut InlineTui,
		user_prompt: String,
		messages: &[Message],
	) -> Result<Self> {
		tui.commit_user_prompt(&user_prompt)?;
		let _ = crate::loop_v1::tools::checkpoint::CHECKPOINT_MGR.save(
			Some("auto:last-turn"),
			Some("automatic pre-turn snapshot"),
			None,
		);

		let ccfg = super::prune::GLOBAL_COMPACTION.snapshot();
		let (base_history, _) = super::prune::prune_messages_with_options(
			messages,
			&super::prune::PruneOptions::from_config(&ccfg),
		);
		let now = Instant::now();

		let (stream, retry_sleep) =
			if let Some(pace_delay) = GLOBAL_RATE_PACER.required_pacing_delay() {
				(
					None,
					Some(PendingBackoff {
						sleep: Box::pin(time::sleep(pace_delay)),
						wake_at: now + pace_delay,
						total_delay: pace_delay,
						attempt: 1,
						max_attempts: 1,
						label: "rate-limit pacing".to_string(),
						provider: None,
						summary: "smoothing burst rate after recent 429 response".to_string(),
					}),
				)
			} else {
				(
					Some(build_stream(
						agent,
						user_prompt.clone(),
						base_history.clone(),
					)),
					None,
				)
			};

		let mut ui = TurnUiState::new();
		ui.max_steps = crate::loop_v1::budget::active_budget().snapshot().max_turns;
		let mut turn = Self {
			agent,
			user_prompt,
			base_history,
			completed_step_messages: Vec::new(),
			pending_tool_calls: Vec::new(),
			pending_tool_results: Vec::new(),
			retry_attempt: 0,
			retry_sleep,
			last_activity_at: now,
			stream,
			ui,
			accumulated_text: String::new(),
			finished_response: None,
		};
		turn.tick_backoff_countdown();
		Ok(turn)
	}

	pub fn is_sleeping(&self) -> bool {
		self.retry_sleep.is_some()
	}

	/// Update the live preview bar and status phase with a real-time countdown during backoff sleeps.
	pub fn tick_backoff_countdown(&mut self) {
		if let Some(b) = &self.retry_sleep {
			let rem = b.wake_at.saturating_duration_since(Instant::now());
			self.ui.phase = format!(
				"⏳ {} · retry {}/{} in {:.1}s",
				b.label,
				b.attempt,
				b.max_attempts,
				rem.as_secs_f64()
			);
			self.ui.live = LivePart::Backoff {
				label: b.label.clone(),
				provider: b.provider.clone(),
				summary: b.summary.clone(),
				attempt: b.attempt,
				max_attempts: b.max_attempts,
				remaining: rem,
				total: b.total_delay,
			};
		}
	}

	/// Resume the multi-turn stream once the backoff sleep timer completes.
	pub fn resume_after_backoff(&mut self) {
		self.retry_sleep = None;
		self.ui.active_tools.clear();
		self.ui.live = LivePart::None;
		self.ui.phase = format!("retrying request (attempt {})", self.retry_attempt);
		self.last_activity_at = Instant::now();

		self.flush_completed_tool_batch();

		let stream = if self.completed_step_messages.is_empty() {
			build_stream(
				self.agent,
				self.user_prompt.clone(),
				self.base_history.clone(),
			)
		} else {
			let mut resumed_history = Vec::with_capacity(
				self.base_history.len() + 1 + self.completed_step_messages.len(),
			);
			resumed_history.extend(self.base_history.iter().cloned());
			resumed_history.push(Message::user(self.user_prompt.clone()));
			resumed_history.extend(self.completed_step_messages.iter().cloned());

			build_stream(
				self.agent,
				"[continuing turn after transient rate-limit backoff — proceed directly from the completed tool results above without repeating already-applied edits]".to_string(),
				resumed_history,
			)
		};

		self.stream = Some(stream);
	}

	/// Classify a stream error and either arm a `429`/`5xx` backoff timer or format a fatal TUI error.
	pub fn handle_stream_error(
		&mut self,
		raw_err: &str,
		tui: &mut InlineTui,
		verbosity: Verbosity,
	) -> Result<StreamErrorDisposition> {
		let _ = self.flush_live_to_scrollback(tui, verbosity);
		self.stream = None;
		self.ui.active_tools.clear();

		let info: ClassifiedLlmError = classify_llm_error(raw_err);
		if info.kind == LlmErrorKind::RateLimited {
			GLOBAL_RATE_PACER.note_rate_limited();
		}
		let max_attempts = info.kind.max_retries();

		if info.kind == LlmErrorKind::ContextLengthExceeded
			&& self.retry_attempt == 0
			&& (!self.base_history.is_empty() || !self.completed_step_messages.is_empty())
		{
			self.accumulated_text.clear();
			self.retry_attempt += 1;
			let before_base = self.base_history.len();
			let ccfg = super::prune::GLOBAL_COMPACTION.snapshot();
			super::commands::compact_messages_with_rollup_style(
				&mut self.base_history,
				ccfg.keep_messages.min(8),
				true,
			);
			let mut ultra_base =
				super::prune::PruneOptions::for_mode(super::prune::CompactionMode::Ultra);
			ultra_base.keep_recent_tool_turns = 0;
			let _ = super::prune::prune_messages_in_place_with_options(
				&mut self.base_history,
				&ultra_base,
			);
			let mut ultra_step =
				super::prune::PruneOptions::for_mode(super::prune::CompactionMode::Ultra);
			ultra_step.keep_recent_tool_turns = 1;
			let _ = super::prune::prune_messages_in_place_with_options(
				&mut self.completed_step_messages,
				&ultra_step,
			);
			let after_base = self.base_history.len();

			tui.commit_system_note(
				"context-overflow recovery",
				vec![Line::from(Span::styled(
					format!(
						"⚡ provider context window exceeded — compacted history ({before_base} -> {after_base} msgs) and retrying automatically"
					),
					Style::default().fg(ACCENT_WARN).add_modifier(Modifier::BOLD),
				))],
			)?;

			let delay = Duration::from_millis(250);
			self.retry_sleep = Some(PendingBackoff {
				sleep: Box::pin(time::sleep(delay)),
				wake_at: Instant::now() + delay,
				total_delay: delay,
				attempt: 1,
				max_attempts: 1,
				label: "context compaction".to_string(),
				provider: info.provider.clone(),
				summary: "retrying with compacted conversation history".to_string(),
			});
			self.tick_backoff_countdown();
			return Ok(StreamErrorDisposition::BackingOff);
		}

		if info.kind.is_retryable() && self.retry_attempt < max_attempts {
			self.accumulated_text.clear();
			self.retry_attempt += 1;
			let attempt = self.retry_attempt;
			let delay = compute_backoff_delay(&info, attempt);
			let wake_at = Instant::now() + delay;

			let prov_note = info
				.provider
				.as_deref()
				.map(|p| format!(" via {p}"))
				.unwrap_or_default();

			tui.commit_system_note(
				"rate-limit / transient backoff",
				vec![
					Line::from(vec![
						Span::styled(
							format!("⏳ {}{prov_note}", info.kind.short_label()),
							Style::default()
								.fg(ACCENT_WARN)
								.add_modifier(Modifier::BOLD),
						),
						Span::styled(
							format!(
								" — sleeping {:.1}s before retry {attempt}/{max_attempts} (Alt+R to retry now)",
								delay.as_secs_f64()
							),
							Style::default().fg(TEXT_BODY),
						),
					]),
					Line::from(Span::styled(
						info.clean_message.clone(),
						Style::default().fg(TEXT_DIM),
					)),
				],
			)?;

			self.retry_sleep = Some(PendingBackoff {
				sleep: Box::pin(time::sleep(delay)),
				wake_at,
				total_delay: delay,
				attempt,
				max_attempts,
				label: info.kind.short_label().to_string(),
				provider: info.provider.clone(),
				summary: info.clean_message.clone(),
			});
			self.tick_backoff_countdown();
			return Ok(StreamErrorDisposition::BackingOff);
		}

		Ok(StreamErrorDisposition::Fatal(info.format_for_tui()))
	}

	pub fn finish(
		&mut self,
		tui: &mut InlineTui,
		messages: &mut Vec<Message>,
		verbosity: Verbosity,
		session_cost: f64,
	) -> Result<()> {
		self.flush_live_to_scrollback(tui, verbosity)?;

		let user_msg = Message::user(self.user_prompt.clone());
		if let Some(resp) = self.finished_response.take() {
			if !messages.is_empty() && resp.messages.starts_with(messages) {
				*messages = resp.messages;
			} else if resp.messages.first() == Some(&user_msg) {
				messages.extend(resp.messages);
			} else if !resp.messages.is_empty() {
				messages.push(user_msg);
				messages.extend(resp.messages);
			} else {
				messages.push(user_msg);
				messages.push(Message::assistant(std::mem::take(
					&mut self.accumulated_text,
				)));
			}
		} else {
			tui.commit_turn_footer(
				self.ui.started_at.elapsed(),
				None,
				None,
				None,
				None,
				None,
				None,
				session_cost,
				Some("stream ended without usage metadata"),
			)?;
			messages.push(user_msg);
			messages.append(&mut self.completed_step_messages);
			if !self.accumulated_text.is_empty() {
				messages.push(Message::assistant(std::mem::take(
					&mut self.accumulated_text,
				)));
			}
		}

		Ok(())
	}

	pub fn cancel(
		&mut self,
		tui: &mut InlineTui,
		messages: &mut Vec<Message>,
		verbosity: Verbosity,
		session_cost: f64,
	) -> Result<()> {
		self.retry_sleep = None;
		self.stream = None;
		let _ = self.flush_live_to_scrollback(tui, verbosity);
		tui.commit_turn_footer(
			self.ui.started_at.elapsed(),
			None,
			None,
			None,
			None,
			None,
			None,
			session_cost,
			Some("cancelled"),
		)?;
		self.flush_completed_tool_batch();
		record_interrupted_history(
			messages,
			std::mem::take(&mut self.user_prompt),
			std::mem::take(&mut self.completed_step_messages),
			std::mem::take(&mut self.accumulated_text),
		);
		Ok(())
	}

	pub fn abort_with_formatted_error(
		mut self,
		tui: &mut InlineTui,
		messages: &mut Vec<Message>,
		formatted_err: &str,
	) -> Result<()> {
		tui.commit_error(formatted_err)?;
		self.flush_completed_tool_batch();
		record_interrupted_history(
			messages,
			self.user_prompt,
			self.completed_step_messages,
			self.accumulated_text,
		);
		Ok(())
	}
}

fn build_stream<'a>(
	agent: &'a Agent,
	prompt: String,
	history: Vec<Message>,
) -> AgentStream<'a> {
	Box::pin(
		agent
			.prompt(prompt)
			.history(history)
			.stream()
			.map(|item| item.map_err(|e| -> crate::AnyError { Box::new(e) })),
	)
}

#[allow(clippy::large_enum_variant)]
pub(super) enum TurnPollEvent {
	Stream(Option<Result<MultiTurnStreamItem>>),
	BackoffElapsed,
	StreamStalled,
}

pub(super) async fn poll_active_turn(turn: &mut ActiveTurn<'_>) -> TurnPollEvent {
	if let Some(backoff) = turn.retry_sleep.as_mut() {
		backoff.sleep.as_mut().await;
		return TurnPollEvent::BackoffElapsed;
	}
	let active_tools_empty = turn.ui.active_tools.is_empty();
	let idle_deadline = turn.last_activity_at + STREAM_IDLE_TIMEOUT;
	if let Some(stream) = turn.stream.as_mut() {
		if active_tools_empty {
			tokio::select! {
				biased;
				item = stream.next() => return TurnPollEvent::Stream(item),
				() = time::sleep_until(time::Instant::from_std(idle_deadline)) => {
					return TurnPollEvent::StreamStalled;
				}
			}
		}
		return TurnPollEvent::Stream(stream.next().await);
	}
	std::future::pending().await
}

fn record_interrupted_history(
	messages: &mut Vec<Message>,
	user_prompt: String,
	completed_steps: Vec<Message>,
	accumulated_text: String,
) {
	if user_prompt.is_empty() {
		return;
	}
	messages.push(Message::user(user_prompt));
	messages.extend(completed_steps);
	if accumulated_text.trim().is_empty() {
		messages.push(Message::assistant("[turn interrupted]"));
	} else {
		messages.push(Message::assistant(format!(
			"{accumulated_text}\n\n[turn interrupted]"
		)));
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn interrupted_history_preserves_completed_tool_steps() {
		let mut history = Vec::new();
		let step = vec![Message::assistant("intermediate step")];
		record_interrupted_history(
			&mut history,
			"refactor foo".to_string(),
			step,
			"partial reply".to_string(),
		);
		assert_eq!(history.len(), 3);
	}
}
