//! TUI state models, `serde`-backed verbosity modes, and duration formatting.

use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Rows of a tool result kept in the transcript before "… +N lines" takes over.
pub(crate) const VERBOSE_TOOL_MAX_LINES: usize = 8;
pub(crate) const COMPACT_TOOL_MAX_LINES: usize = 2;
pub(crate) const SPINNER_FRAMES: &[&str] = &["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

/// Controls how much reasoning and tool payload detail is committed to scrollback.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Verbosity {
	#[default]
	#[serde(alias = "v")]
	Verbose,
	#[serde(alias = "f", alias = "all")]
	Full,
	#[serde(alias = "c", alias = "quiet")]
	Compact,
}

impl Verbosity {
	pub fn cycle(self) -> Self {
		match self {
			Self::Verbose => Self::Full,
			Self::Full => Self::Compact,
			Self::Compact => Self::Verbose,
		}
	}

	pub fn from_arg(arg: &str) -> Option<Self> {
		let normalized = arg.trim().to_ascii_lowercase();
		serde_json::from_value(Value::String(normalized)).ok()
	}

	pub fn label(self) -> &'static str {
		match self {
			Self::Verbose => "verbose",
			Self::Full => "full",
			Self::Compact => "compact",
		}
	}
}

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
			max_steps: crate::loop_v1::budget::DEFAULT_ORCHESTRATOR_MAX_TURNS,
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

pub(crate) fn format_duration(d: Duration) -> String {
	let ms = d.as_millis();
	if ms < 1_000 {
		format!("{ms}ms")
	} else {
		format!("{:.1}s", d.as_secs_f64())
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn verbosity_cycles_and_parses_serde_aliases() {
		assert_eq!(Verbosity::Verbose.cycle(), Verbosity::Full);
		assert_eq!(Verbosity::Full.cycle(), Verbosity::Compact);
		assert_eq!(Verbosity::Compact.cycle(), Verbosity::Verbose);

		assert_eq!(Verbosity::from_arg("Full"), Some(Verbosity::Full));
		assert_eq!(Verbosity::from_arg("quiet"), Some(Verbosity::Compact));
		assert_eq!(Verbosity::from_arg("v"), Some(Verbosity::Verbose));
		assert_eq!(Verbosity::from_arg("invalid"), None);
		assert_eq!(
			serde_json::to_string(&Verbosity::Compact).unwrap(),
			"\"compact\""
		);
	}
}
