//! Streaming multi-turn state machine with `429` rate-limit backoff and step recovery.
//!
//! Submodules:
//! - [`stream`]: Streaming `MultiTurnStreamItem` chunk handler and completed tool-batch flusher.

mod stream;

use std::{
	future::Future,
	pin::Pin,
	task::Poll,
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
	message::{Message, ToolCall, ToolResult, ToolResultContent, UserContent},
	run::PromptResponse,
	tool::ToolExecutionError,
};
use serde_json::json;
use tokio::time::{self, Sleep};

use crate::{
	Result,
	loop_v1::{
		clipboard::ClipboardImage,
		llm_retry::{
			ClassifiedLlmError, GLOBAL_RATE_PACER, LlmErrorKind, classify_llm_error,
			compute_backoff_delay,
		},
		mentions::{expand, split_own_shell},
		tools::shell::{self, OwnCommandOutput},
		tui::{
			ActiveTool, InlineTui, LivePart, TurnUiState, Verbosity, format_tool_result_lines,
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

type ShellResult = std::result::Result<OwnCommandOutput, ToolExecutionError>;

/// The user's own `$` command, which runs before the model is asked anything.
struct OwnShellRun {
	command: String,
	started_at: Instant,
	/// The `$` runs before this prompt, for the model and nowhere else.
	preamble: String,
	/// What was typed under the command line, as the model reads it.
	rest: String,
	/// Images read from the clipboard, to go with the rest.
	images: Vec<ClipboardImage>,
	/// The run while it is going, and its result once it has ended.
	run: Option<Pin<Box<dyn Future<Output = ShellResult> + Send>>>,
	result: Option<ShellResult>,
}

/// What came of the user's own command.
#[derive(Debug)]
pub(super) enum OwnShellOutcome {
	/// There is a prompt under the command line, and the model is being asked about it now.
	Continue,
	/// The command was the whole prompt. The turn is over without a model call: the run is kept
	/// for the model until the next prompt, and the images go back to the draft.
	Done {
		run: String,
		images: Vec<ClipboardImage>,
	},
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
	/// The prompt as the model reads it: its text, with `@` files and any image brought along.
	user_message: Message,
	/// Set while the user's own `$` command runs; the model is asked nothing until it is done.
	own_shell: Option<OwnShellRun>,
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
	/// `preamble` is what the model reads before the prompt and nothing on screen shows: the `$`
	/// commands run since the last turn. `images` were read from the clipboard and go along.
	pub fn start(
		agent: &'a Agent,
		tui: &mut InlineTui,
		user_prompt: String,
		preamble: String,
		verbosity: Verbosity,
		images: Vec<ClipboardImage>,
		messages: &[Message],
	) -> Result<Self> {
		// An image sent with nothing typed stands as the prompt.
		let typed = user_prompt;
		let only_images = typed.trim().is_empty() && !images.is_empty();
		let shown = || {
			if only_images {
				"(an image, and nothing else)".to_string()
			} else {
				typed.clone()
			}
		};
		tui.commit_user_prompt(&shown())?;
		if !images.is_empty() {
			let name = if images.len() == 1 {
				"image attached"
			} else {
				"images attached"
			};
			tui.commit_note_line(
				name,
				vec![Span::styled(
					describe(&images),
					Style::default().fg(TEXT_DIM),
				)],
			)?;
		}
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
		let mut ui = TurnUiState::new();
		ui.max_steps = crate::loop_v1::budget::active_budget().snapshot().max_turns;

		let (own_shell, user_message) = match split_own_shell(&typed) {
			// A `$` line is a command of the user's own. It runs before the model is asked
			// anything, and what it printed goes to the model with the rest of the prompt.
			Some((command, rest)) => {
				tui.commit_tool_call("shell", &json!({ "command": command }), verbosity)?;
				ui.phase = "running shell".to_string();
				ui.active_tools.push(ActiveTool {
					id: "own-shell".to_string(),
					name: "shell".to_string(),
					started_at: now,
				});
				(
					Some(OwnShellRun {
						command: command.clone(),
						started_at: now,
						preamble,
						rest: expand(&rest),
						images,
						run: Some(Box::pin(shell::run_own_command(
							command,
							Duration::from_secs(shell::MAX_TIMEOUT_SECS),
						))),
						result: None,
					}),
					Message::user(String::new()),
				)
			}
			// Anything else has its `@` mentions and its images brought along.
			None => (
				None,
				model_message(format!("{preamble}{}", expand(&typed)), &images),
			),
		};

		let (stream, retry_sleep) = if own_shell.is_some() {
			(None, None)
		} else if let Some(pace_delay) = GLOBAL_RATE_PACER.required_pacing_delay() {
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
					user_message.clone(),
					base_history.clone(),
				)),
				None,
			)
		};

		let mut turn = Self {
			agent,
			user_message,
			own_shell,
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
				"{} · retry {}/{} in {:.1}s",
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
				self.user_message.clone(),
				self.base_history.clone(),
			)
		} else {
			let mut resumed_history = Vec::with_capacity(
				self.base_history.len() + 1 + self.completed_step_messages.len(),
			);
			resumed_history.extend(self.base_history.iter().cloned());
			resumed_history.push(self.user_message.clone());
			resumed_history.extend(self.completed_step_messages.iter().cloned());

			build_stream(
				self.agent,
				Message::user(
					"[continuing turn after transient rate-limit backoff — proceed directly from \
					 the completed tool results above without repeating already-applied edits]",
				),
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
						"provider context window exceeded — compacted history ({before_base} -> {after_base} msgs) and retrying automatically"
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
							format!("{}{prov_note}", info.kind.short_label()),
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
	) -> Result<()> {
		self.flush_live_to_scrollback(tui, verbosity)?;

		let user_msg = self.user_message.clone();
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

	/// Show how the user's own command ended, then ask the model about the rest of the prompt,
	/// or end the turn there when the command was the whole of it.
	pub fn finish_own_shell(
		&mut self,
		tui: &mut InlineTui,
		verbosity: Verbosity,
	) -> Result<OwnShellOutcome> {
		let Some(run) = self.own_shell.take() else {
			return Ok(OwnShellOutcome::Done {
				run: String::new(),
				images: Vec::new(),
			});
		};
		self.ui.active_tools.clear();
		self.ui.phase = "thinking".to_string();
		let outcome = run.result.unwrap_or_else(|| {
			Err(ToolExecutionError::other(
				"the run was dropped before it ended",
			))
		});
		let lines = match &outcome {
			Ok(output) => {
				format_tool_result_lines(&[ToolResultContent::text(output.shown.clone())])
			}
			Err(error) => vec![Line::from(Span::styled(
				format!("$ {} did not run: {error}", run.command),
				Style::default().fg(TEXT_DIM),
			))],
		};
		tui.commit_tool_result(
			"shell",
			outcome.is_err(),
			Some(run.started_at.elapsed()),
			lines,
			verbosity,
		)?;
		let shown_to_model = match outcome {
			Ok(output) => output.model,
			Err(error) => format!("$ {}\nit did not run: {error}", run.command),
		};
		if run.rest.trim().is_empty() {
			return Ok(OwnShellOutcome::Done {
				run: shown_to_model,
				images: run.images,
			});
		}
		let prompt = format!(
			"{}I have just run this command in the shell myself, so there is no need to run it \
			 again:\n\n{shown_to_model}\n\n{}",
			run.preamble, run.rest
		);
		let message = model_message(prompt, &run.images);
		self.stream = Some(build_stream(self.agent, message, self.base_history.clone()));
		Ok(OwnShellOutcome::Continue)
	}

	pub fn cancel(
		&mut self,
		tui: &mut InlineTui,
		messages: &mut Vec<Message>,
		verbosity: Verbosity,
	) -> Result<()> {
		// The user's own command is killed with its run.
		self.own_shell = None;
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
			Some("cancelled"),
		)?;
		self.flush_completed_tool_batch();
		record_interrupted_history(
			messages,
			self.user_message.clone(),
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
			self.user_message,
			self.completed_step_messages,
			self.accumulated_text,
		);
		Ok(())
	}
}

/// The prompt as the model reads it: its text, then any image read from the clipboard. An
/// image sent with nothing typed asks for itself.
fn model_message(prompt: String, images: &[ClipboardImage]) -> Message {
	if images.is_empty() {
		return Message::user(prompt);
	}
	let text = if prompt.trim().is_empty() {
		"Look at this image. Tell me what you see.".to_string()
	} else {
		prompt
	};
	let mut content = vec![UserContent::text(text)];
	content.extend(images.iter().map(ClipboardImage::to_content));
	Message::User { content }
}

/// `1100×496 png, 640×480 jpeg`: the images as the transcript names them.
fn describe(images: &[ClipboardImage]) -> String {
	images
		.iter()
		.map(ClipboardImage::describe)
		.collect::<Vec<_>>()
		.join(", ")
}

fn build_stream<'a>(
	agent: &'a Agent,
	prompt: Message,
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
	/// The user's own command has ended, well or badly.
	OwnShellDone,
}

pub(super) async fn poll_active_turn(turn: &mut ActiveTurn<'_>) -> TurnPollEvent {
	if let Some(backoff) = turn.retry_sleep.as_mut() {
		backoff.sleep.as_mut().await;
		return TurnPollEvent::BackoffElapsed;
	}
	// The run is polled where it lies and its result kept, so a poll that is dropped for another
	// turn's event loses nothing of it.
	if let Some(run) = turn.own_shell.as_mut() {
		if let Some(run_future) = run.run.as_mut()
			&& let Poll::Ready(result) = futures::poll!(run_future.as_mut())
		{
			run.run = None;
			run.result = Some(result);
		}
		if run.result.is_some() {
			return TurnPollEvent::OwnShellDone;
		}
		std::future::pending::<TurnPollEvent>().await;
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
	user_message: Message,
	completed_steps: Vec<Message>,
	accumulated_text: String,
) {
	messages.push(user_message);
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
			Message::user("refactor foo"),
			step,
			"partial reply".to_string(),
		);
		assert_eq!(history.len(), 3);
	}
}
