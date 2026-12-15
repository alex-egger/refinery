//! The window's model of the conversation: what the loop commits, as plain data.
//!
//! The terminal is handed rows already laid out for a screen of one width. The window keeps the
//! text of them and lays it out itself, so every kind of block the loop commits is one [`Item`]
//! here. Nothing in this module needs the renderer: it is built from the terminal crate's own
//! types, and its tests run with no feature, no window and no GPU.

use std::time::Duration;

use ratatui::text::{Line, Span};
use refinery_tui::{BannerFacts, TurnFooter};

/// One block of the conversation, as the loop committed it.
#[derive(Debug, Clone, PartialEq)]
pub enum Item {
	/// The welcome card a session opens with.
	Banner(Banner),
	/// What the user asked.
	User { text: String },
	/// What the model answered, as Markdown.
	Assistant { markdown: String },
	/// What the model reasoned, which the loop commits at full verbosity only.
	Reasoning { text: String },
	/// A call the model made: the tool, and its arguments as compact JSON.
	ToolCall { name: String, arguments: String },
	/// What a tool gave back, under its call.
	ToolResult {
		name: String,
		is_error: bool,
		elapsed: Option<Duration>,
		body: Vec<String>,
	},
	/// A note: its title and the lines under it.
	Note { title: String, body: Vec<String> },
	/// A note short enough to be its own row: its title, and the rest of that row.
	NoteLine { title: String, rest: String },
	/// Something that went wrong.
	Error { message: String },
	/// The line that closes a turn: how long it took, and what it cost.
	Footer(TurnFacts),
}

/// What the welcome card says about the session that booted.
#[derive(Debug, Clone, PartialEq)]
pub struct Banner {
	pub version: String,
	pub workspace: String,
	pub model: String,
	pub provider: String,
	/// Where the model's requests are sent.
	pub endpoint: String,
	pub native_tool_count: usize,
	pub total_tool_count: usize,
	/// Each connected MCP server and how many tools it contributes.
	pub mcp_connected: Vec<(String, usize)>,
	pub warnings: Vec<String>,
	pub boot_elapsed: Duration,
}

/// What closes a turn. Every token count and the cost are absent when the turn reported no
/// usage.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TurnFacts {
	pub elapsed: Duration,
	pub input_tokens: Option<u64>,
	pub output_tokens: Option<u64>,
	pub reasoning_tokens: Option<u64>,
	pub total_tokens: Option<u64>,
	pub cached_tokens: Option<u64>,
	pub turn_cost: Option<f64>,
	/// Why the turn did not land on its own terms, when it did not.
	pub note: Option<String>,
}

impl Item {
	/// The kind of block, as one lower-case word: what a driven run prints, and what a page
	/// picks its look by.
	pub fn kind(&self) -> &'static str {
		match self {
			Item::Banner(_) => "banner",
			Item::User { .. } => "user",
			Item::Assistant { .. } => "assistant",
			Item::Reasoning { .. } => "reasoning",
			Item::ToolCall { .. } => "tool_call",
			Item::ToolResult { .. } => "tool_result",
			Item::Note { .. } => "note",
			Item::NoteLine { .. } => "note_line",
			Item::Error { .. } => "error",
			Item::Footer(_) => "footer",
		}
	}
}

impl Banner {
	pub fn of(facts: &BannerFacts<'_>) -> Self {
		Self {
			version: facts.version.to_string(),
			workspace: facts.workspace.to_string(),
			model: facts.model.to_string(),
			provider: facts.provider.to_string(),
			endpoint: facts.endpoint.to_string(),
			native_tool_count: facts.native_tool_count,
			total_tool_count: facts.total_tool_count,
			mcp_connected: facts
				.mcp_connected
				.iter()
				.map(|(server, tools)| (server.clone(), *tools))
				.collect(),
			warnings: facts.warnings.to_vec(),
			boot_elapsed: facts.boot_elapsed,
		}
	}
}

impl TurnFacts {
	pub fn of(footer: TurnFooter<'_>) -> Self {
		Self {
			elapsed: footer.elapsed,
			input_tokens: footer.input_tokens,
			output_tokens: footer.output_tokens,
			reasoning_tokens: footer.reasoning_tokens,
			total_tokens: footer.total_tokens,
			cached_tokens: footer.cached_tokens,
			turn_cost: footer.turn_cost,
			note: footer.note.map(str::to_string),
		}
	}

	/// The line that closes a turn, as the window says it: how long it took, what it used, what
	/// it cost, and why it stopped when it did not land on its own terms.
	pub fn said(&self) -> String {
		let mut said = self.numbers();
		if let Some(note) = &self.note {
			said.push_str(&format!(" · {note}"));
		}
		said
	}

	/// The numbers of a turn alone: how long it took, what it used, and what it cost. Every
	/// count and the cost are left out when the turn reported none.
	pub fn numbers(&self) -> String {
		let mut said = format!("turn · {}", refinery_tui::format_duration(self.elapsed));
		if let Some(total) = self.total_tokens {
			said.push_str(&format!(
				" · {} tok",
				refinery_tui::theme::format_tokens(total)
			));
		}
		if let Some(cost) = self.turn_cost {
			said.push_str(&format!(" · ${cost:.4}"));
		}
		said
	}
}

/// The text of the spans of one row, joined: what the row says, without how it was styled.
pub fn text_of_spans(spans: &[Span<'_>]) -> String {
	spans.iter().map(|span| span.content.as_ref()).collect()
}

/// The text of one row.
pub fn text_of_line(line: &Line<'_>) -> String {
	text_of_spans(&line.spans)
}

/// The text of rows, one string each.
pub fn text_of_lines(lines: &[Line<'_>]) -> Vec<String> {
	lines.iter().map(text_of_line).collect()
}

#[cfg(test)]
mod tests {
	use super::*;
	use ratatui::style::Color;
	use ratatui::text::Span;

	fn styled_row() -> Line<'static> {
		Line::from(vec![
			Span::styled("· ", Color::DarkGray),
			Span::raw("models"),
			Span::styled(" 3 here", Color::Cyan),
		])
	}

	#[test]
	fn a_row_keeps_its_text_and_loses_its_style() {
		assert_eq!(text_of_line(&styled_row()), "· models 3 here");
	}

	#[test]
	fn rows_keep_their_order_and_an_empty_row_stays_empty() {
		let rows = [styled_row(), Line::from("")];
		assert_eq!(text_of_lines(&rows), ["· models 3 here", ""]);
	}

	#[test]
	fn spans_are_joined_and_nothing_is_joined_to_nothing() {
		assert_eq!(text_of_spans(&[Span::raw("a"), Span::raw("b")]), "ab");
		assert_eq!(text_of_spans(&[]), "");
	}

	#[test]
	fn every_kind_has_its_own_word() {
		let items = [
			Item::User {
				text: String::new(),
			},
			Item::Assistant {
				markdown: String::new(),
			},
			Item::Reasoning {
				text: String::new(),
			},
			Item::ToolCall {
				name: "grep".into(),
				arguments: "{}".into(),
			},
			Item::ToolResult {
				name: "grep".into(),
				is_error: false,
				elapsed: None,
				body: Vec::new(),
			},
			Item::Note {
				title: "mcp".into(),
				body: Vec::new(),
			},
			Item::NoteLine {
				title: "memory".into(),
				rest: String::new(),
			},
			Item::Error {
				message: "no file".into(),
			},
			Item::Footer(TurnFacts::default()),
			Item::Banner(Banner {
				version: "0.1.0".into(),
				workspace: "refinery".into(),
				model: "m".into(),
				provider: "local".into(),
				endpoint: "127.0.0.1".into(),
				native_tool_count: 61,
				total_tool_count: 76,
				mcp_connected: Vec::new(),
				warnings: Vec::new(),
				boot_elapsed: Duration::ZERO,
			}),
		];
		let words: Vec<&str> = items.iter().map(Item::kind).collect();
		assert_eq!(
			words,
			[
				"user",
				"assistant",
				"reasoning",
				"tool_call",
				"tool_result",
				"note",
				"note_line",
				"error",
				"footer",
				"banner"
			]
		);
	}

	#[test]
	fn a_footer_keeps_what_was_reported_and_leaves_the_rest_absent() {
		let facts = TurnFacts::of(TurnFooter {
			elapsed: Duration::from_millis(1500),
			input_tokens: Some(120),
			output_tokens: None,
			reasoning_tokens: None,
			total_tokens: None,
			cached_tokens: None,
			turn_cost: None,
			note: Some("stopped at the budget"),
		});
		assert_eq!(facts.elapsed, Duration::from_millis(1500));
		assert_eq!(facts.input_tokens, Some(120));
		assert_eq!(facts.output_tokens, None);
		assert_eq!(facts.turn_cost, None);
		assert_eq!(facts.note.as_deref(), Some("stopped at the budget"));
		assert_eq!(
			facts.said(),
			"turn · 1.5s · stopped at the budget",
			"tokens the turn did not report are not said"
		);
	}

	#[test]
	fn a_closing_line_says_what_was_reported() {
		let facts = TurnFacts {
			elapsed: Duration::from_millis(20_400),
			total_tokens: Some(12_345),
			cached_tokens: Some(9_000),
			turn_cost: Some(0.0031),
			..TurnFacts::default()
		};
		assert_eq!(facts.said(), "turn · 20.4s · 12,345 tok · $0.0031");
	}

	#[test]
	fn a_banner_is_owned_and_counts_what_is_held() {
		let servers = [("context7".to_string(), 3usize)];
		let facts = BannerFacts {
			version: "0.1.0",
			workspace: "refinery",
			model: "lfm2.5-1.2b-instruct",
			provider: "local",
			endpoint: "127.0.0.1",
			native_tool_count: 61,
			total_tool_count: 64,
			mcp_connected: &servers,
			warnings: &["one server did not start".to_string()],
			boot_elapsed: Duration::from_millis(900),
		};
		let banner = Banner::of(&facts);
		assert_eq!(banner.mcp_connected, servers);
		assert_eq!(banner.total_tool_count - banner.native_tool_count, 3);
		assert_eq!(banner.warnings, ["one server did not start"]);
		assert_eq!(banner.boot_elapsed, Duration::from_millis(900));
	}
}
