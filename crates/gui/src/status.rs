//! The facts the terminal shows in its deck and its status line, as plain data.
//!
//! The loop hands the terminal a snapshot that borrows from the session for the length of one
//! frame. The window is on another thread, so it is handed [`Status`]: the same facts, owned.
//! Nothing in this module needs the renderer, and its tests run with no window.

use std::time::{Duration, Instant};

use refinery_tui::{LivePart, StatusSnapshot, TurnUiState, Verbosity};

/// What the deck and the status line say, as of the loop's last frame.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Status {
	pub workspace: String,
	pub model: String,
	pub tool_count: usize,
	pub message_count: usize,
	pub verbosity: Verbosity,
	pub session_cost: f64,
	pub max_session_cost_usd: Option<f64>,
	/// Model calls of this session that carry no price, so the dollars are not the whole.
	pub session_unpriced: u64,
	pub session_tokens: u64,
	pub session_cached_tokens: u64,
	pub queued_prompts: usize,
	pub queued_items: Vec<String>,
	pub active_subagents: usize,
	pub queued_subagents: usize,
	pub completed_subagents: usize,
	pub unverified_files: usize,
	/// The turn that is running, if one is.
	pub turn: Option<Turn>,
	/// How full the context is taken to be, and the size it is kept under.
	pub context_tokens: usize,
	pub context_limit: Option<usize>,
}

/// A turn in flight.
#[derive(Debug, Clone, PartialEq)]
pub struct Turn {
	pub started_at: Instant,
	pub phase: String,
	/// What the model is writing or waiting on right now, which is committed when it is done.
	pub live: Live,
	pub active_tools: Vec<RunningTool>,
	pub streamed_chars: usize,
	pub step: usize,
	pub max_steps: usize,
}

/// A tool call that is running.
#[derive(Debug, Clone, PartialEq)]
pub struct RunningTool {
	pub id: String,
	pub name: String,
	pub started_at: Instant,
}

/// The live region: what is on the screen before it is committed.
#[derive(Debug, Clone, PartialEq)]
pub enum Live {
	None,
	Reasoning {
		text: String,
	},
	/// The arguments of a call, as they stream.
	ToolArgs {
		name: String,
		json: String,
	},
	Text {
		markdown: String,
	},
	/// A rate limit is backing off.
	Backoff {
		label: String,
		provider: Option<String>,
		summary: String,
		attempt: u32,
		max_attempts: u32,
		remaining: Duration,
		total: Duration,
	},
}

impl Status {
	/// The snapshot, owned. The context gauge is the terminal's own: the estimate is taken from
	/// the history by the front-end, which has watched it grow.
	pub fn of(
		snapshot: &StatusSnapshot<'_>,
		context_tokens: usize,
		context_limit: Option<usize>,
	) -> Self {
		Self {
			workspace: snapshot.workspace.to_string(),
			model: snapshot.model.to_string(),
			tool_count: snapshot.tool_count,
			message_count: snapshot.message_count,
			verbosity: snapshot.verbosity,
			session_cost: snapshot.session_cost,
			max_session_cost_usd: snapshot.max_session_cost_usd,
			session_unpriced: snapshot.session_unpriced,
			session_tokens: snapshot.session_tokens,
			session_cached_tokens: snapshot.session_cached_tokens,
			queued_prompts: snapshot.queued_prompts,
			queued_items: snapshot.queued_items.to_vec(),
			active_subagents: snapshot.active_subagents,
			queued_subagents: snapshot.queued_subagents,
			completed_subagents: snapshot.completed_subagents,
			unverified_files: snapshot.unverified_files,
			turn: snapshot.turn.map(Turn::of),
			context_tokens,
			context_limit,
		}
	}

	/// Whether a turn is running.
	pub fn busy(&self) -> bool {
		self.turn.is_some()
	}

	/// How full the context is, as a share of its limit: `None` when no limit is set.
	pub fn context_share(&self) -> Option<f64> {
		let limit = self.context_limit?;
		if limit == 0 {
			return None;
		}
		Some(self.context_tokens as f64 / limit as f64)
	}

	/// The spend as the status line says it: the dollars, the cap they are kept under, and the
	/// calls that carry no price.
	pub fn spend_label(&self) -> String {
		let mut said = format!("${:.4}", self.session_cost);
		if let Some(cap) = self.max_session_cost_usd {
			said.push_str(&format!(" / ${cap:.2}"));
		}
		if self.session_unpriced > 0 {
			said.push_str(&format!(" · {} unpriced", self.session_unpriced));
		}
		said
	}

	/// The session's tokens as the status line says them.
	pub fn tokens_label(&self) -> String {
		let total = refinery_tui::theme::format_tokens(self.session_tokens);
		let cached = refinery_tui::theme::format_tokens(self.session_cached_tokens);
		format!("{total} tok · {cached} cached")
	}

	/// How many subagents are out, when any are.
	pub fn subagents_label(&self) -> Option<String> {
		(self.active_subagents + self.queued_subagents > 0).then(|| {
			format!(
				"{} subagents out · {} queued · {} done",
				self.active_subagents, self.queued_subagents, self.completed_subagents
			)
		})
	}
}

impl Turn {
	pub fn of(turn: &TurnUiState) -> Self {
		Self {
			started_at: turn.started_at,
			phase: turn.phase.clone(),
			live: Live::of(&turn.live),
			active_tools: turn
				.active_tools
				.iter()
				.map(|tool| RunningTool {
					id: tool.id.clone(),
					name: tool.name.clone(),
					started_at: tool.started_at,
				})
				.collect(),
			streamed_chars: turn.streamed_chars,
			step: turn.step,
			max_steps: turn.max_steps,
		}
	}

	/// What the deck says the agent is doing: its phase, the tool that is running and how long
	/// it has run, and how far through its steps it is.
	pub fn activity(&self, now: Instant) -> String {
		if let Some(tool) = self.active_tools.first() {
			let running = now.saturating_duration_since(tool.started_at);
			return format!("{} · {}", tool.name, refinery_tui::format_duration(running));
		}
		match &self.live {
			Live::Backoff {
				label,
				attempt,
				max_attempts,
				remaining,
				..
			} => format!(
				"{label} · attempt {attempt}/{max_attempts} · {} left",
				refinery_tui::format_duration(*remaining)
			),
			Live::ToolArgs { name, .. } => format!("{name} · sending its arguments"),
			_ => format!(
				"{} · {} · step {}/{}",
				self.phase,
				refinery_tui::format_duration(now.saturating_duration_since(self.started_at)),
				self.step,
				self.max_steps
			),
		}
	}
}

impl Live {
	pub fn of(live: &LivePart) -> Self {
		match live {
			LivePart::None => Live::None,
			LivePart::Reasoning { text } => Live::Reasoning { text: text.clone() },
			LivePart::ToolArgs { name, json } => Live::ToolArgs {
				name: name.clone(),
				json: json.clone(),
			},
			LivePart::Text { markdown } => Live::Text {
				markdown: markdown.clone(),
			},
			LivePart::Backoff {
				label,
				provider,
				summary,
				attempt,
				max_attempts,
				remaining,
				total,
			} => Live::Backoff {
				label: label.clone(),
				provider: provider.clone(),
				summary: summary.clone(),
				attempt: *attempt,
				max_attempts: *max_attempts,
				remaining: *remaining,
				total: *total,
			},
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	/// A snapshot with nothing borrowed from anywhere, to give the numbers to.
	fn snapshot<'a>(
		queued: &'a [String],
		turn: Option<&'a TurnUiState>,
	) -> StatusSnapshot<'a> {
		StatusSnapshot {
			workspace: "refinery",
			model: "lfm2.5-1.2b-instruct",
			tool_count: 64,
			message_count: 3,
			verbosity: Verbosity::Compact,
			session_cost: 0.0125,
			max_session_cost_usd: Some(5.0),
			session_unpriced: 2,
			session_tokens: 1_200,
			session_cached_tokens: 800,
			queued_prompts: queued.len(),
			queued_items: queued,
			active_subagents: 1,
			queued_subagents: 0,
			completed_subagents: 4,
			unverified_files: 2,
			turn,
		}
	}

	#[test]
	fn a_snapshot_is_owned_whole() {
		let status = Status::of(&snapshot(&["second".to_string()], None), 900, Some(2_000));
		assert_eq!(status.model, "lfm2.5-1.2b-instruct");
		assert_eq!(status.verbosity, Verbosity::Compact);
		assert_eq!(status.queued_items, ["second"]);
		assert_eq!(status.queued_prompts, 1);
		assert_eq!(status.completed_subagents, 4);
		assert_eq!(status.unverified_files, 2);
		assert!(!status.busy());
		assert_eq!(status.context_share(), Some(0.45));
	}

	#[test]
	fn the_gauge_is_absent_without_a_limit_or_with_a_limit_of_nothing() {
		assert_eq!(
			Status::of(&snapshot(&[], None), 900, None).context_share(),
			None
		);
		assert_eq!(
			Status::of(&snapshot(&[], None), 900, Some(0)).context_share(),
			None
		);
	}

	#[test]
	fn a_turn_in_flight_carries_its_live_text_and_its_tool() {
		let mut turn = TurnUiState::new();
		turn.live = LivePart::Text {
			markdown: "Half a sen".into(),
		};
		turn.active_tools.push(refinery_tui::ActiveTool {
			id: "call-1".into(),
			name: "grep".into(),
			started_at: Instant::now(),
		});
		let status = Status::of(&snapshot(&[], Some(&turn)), 900, Some(2_000));
		assert!(status.busy());
		let turn = status.turn.as_ref().expect("the turn is kept");
		assert_eq!(
			turn.live,
			Live::Text {
				markdown: "Half a sen".into()
			}
		);
		assert_eq!(turn.active_tools[0].name, "grep");
		assert!(turn.activity(Instant::now()).starts_with("grep · "));
	}

	#[test]
	fn the_status_line_says_the_spend_its_cap_and_what_is_unpriced() {
		let status = Status::of(&snapshot(&[], None), 0, None);
		assert_eq!(status.spend_label(), "$0.0125 / $5.00 · 2 unpriced");
		assert_eq!(status.tokens_label(), "1,200 tok · 800 cached");
		assert_eq!(
			status.subagents_label().as_deref(),
			Some("1 subagents out · 0 queued · 4 done")
		);
	}

	#[test]
	fn with_nothing_to_mention_the_labels_say_no_more_than_the_facts() {
		let status = Status {
			session_cost: 0.5,
			..Status::default()
		};
		assert_eq!(status.spend_label(), "$0.5000");
		assert_eq!(status.subagents_label(), None);
	}

	#[test]
	fn the_deck_names_a_backoff_and_its_countdown() {
		let mut turn = TurnUiState::new();
		turn.live = LivePart::Backoff {
			label: "429 from the provider".into(),
			provider: Some("openai".into()),
			summary: "rate limited".into(),
			attempt: 2,
			max_attempts: 5,
			remaining: Duration::from_secs(12),
			total: Duration::from_secs(30),
		};
		let status = Status::of(&snapshot(&[], Some(&turn)), 0, None);
		assert_eq!(
			status
				.turn
				.as_ref()
				.map(|turn| turn.activity(Instant::now())),
			Some("429 from the provider · attempt 2/5 · 12.0s left".into())
		);
	}
}
