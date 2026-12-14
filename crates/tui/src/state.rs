//! TUI state models, `serde`-backed verbosity modes, and duration formatting.

use std::time::{Duration, Instant};

/// Rows of a tool result kept in the transcript before "… +N lines" takes over.
pub const VERBOSE_TOOL_MAX_LINES: usize = 8;
pub const COMPACT_TOOL_MAX_LINES: usize = 2;
const SPINNER_FRAMES: &[&str] = &["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

/// The spinner glyph for a frame. It steps every other frame, so it turns at the same speed
/// whatever the frame clock.
pub fn spinner_at(tick: usize) -> &'static str {
	SPINNER_FRAMES[(tick / 2) % SPINNER_FRAMES.len()]
}

pub use refinery_base::verbosity::Verbosity;

#[derive(Debug, Clone)]
pub struct ActiveTool {
	pub id: String,
	pub name: String,
	pub started_at: Instant,
}

#[derive(Debug, Clone)]
pub enum LivePart {
	None,
	Reasoning {
		text: String,
	},
	ToolArgs {
		name: String,
		json: String,
	},
	Text {
		markdown: String,
	},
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

pub struct TurnUiState {
	pub started_at: Instant,
	pub phase: String,
	pub live: LivePart,
	pub active_tools: Vec<ActiveTool>,
	pub streamed_chars: usize,
	pub step: usize,
	pub max_steps: usize,
}

impl Default for TurnUiState {
	fn default() -> Self {
		Self::new()
	}
}

impl TurnUiState {
	pub fn new() -> Self {
		Self {
			started_at: Instant::now(),
			phase: "thinking".to_string(),
			live: LivePart::None,
			active_tools: Vec::new(),
			streamed_chars: 0,
			step: 1,
			max_steps: refinery_base::config::DEFAULT_ORCHESTRATOR_MAX_TURNS,
		}
	}
}

pub struct StatusSnapshot<'a> {
	pub workspace: &'a str,
	pub model: &'a str,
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
	pub queued_items: &'a [String],
	pub active_subagents: usize,
	pub queued_subagents: usize,
	pub completed_subagents: usize,
	pub unverified_files: usize,
	pub turn: Option<&'a TurnUiState>,
}

impl<'a> StatusSnapshot<'a> {
	/// Calculate a real-time estimate of cost accrued during the active streaming turn.
	pub fn live_turn_cost(&self) -> f64 {
		if let Some(turn) = self.turn {
			let tokens = (turn.streamed_chars as f64) / 3.8;
			let rate = if self.model.contains("kimi")
				|| self.model.contains("glm")
				|| self.model.contains("pro")
				|| self.model.contains("opus")
			{
				0.000008
			} else if self.model.contains("flash") {
				0.0000005
			} else {
				0.0000002
			};
			tokens * rate
		} else {
			0.0
		}
	}
}

pub fn format_duration(d: Duration) -> String {
	let ms = d.as_millis();
	if ms < 1_000 {
		format!("{ms}ms")
	} else {
		format!("{:.1}s", d.as_secs_f64())
	}
}
