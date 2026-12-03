//! Permanent transcript rows (`commit_*` methods on [`InlineTui`]).
//!
//! Every block is plain text on the terminal's own background, separated by one blank row:
//! a `❯` prompt, `● name  args` tool calls with `↳` results under them, violet italic reasoning,
//! `· title` notes, `×` errors, and one footer line per turn. Everything the agent calls, reads,
//! or says in a turn stands behind a dim rule in the gutter, so a turn reads as one block.

use std::time::{Duration, Instant};

use ratatui::{
	buffer::Cell,
	style::{Modifier, Style},
	text::{Line, Span},
};
use serde_json::Value;

use crate::Result;

use super::{
	InlineTui, Verbosity,
	boot::build_welcome_banner_lines,
	render::{
		compact_json_summary, format_json_value, markdown_to_owned_lines, prepend_gutter,
		render_plain_lines_to_rows, sanitize_text, truncate_styled_lines, wrap_lines_to_rows,
	},
	state::{COMPACT_TOOL_MAX_LINES, VERBOSE_TOOL_MAX_LINES, format_duration},
	theme::{
		ACCENT_ERR, ACCENT_WARN, BORDER_DIM, BRAND_CYAN, TEXT_BODY, TEXT_BRIGHT, TEXT_DIM,
		TEXT_MUTED, THINK_VIOLET, TOOL_GOLD, format_tokens,
	},
};

impl InlineTui {
	#[allow(clippy::too_many_arguments)]
	pub fn commit_banner(
		&mut self,
		workspace: &str,
		model: &str,
		provider: &str,
		native_tool_count: usize,
		total_tool_count: usize,
		mcp_connected: &[(String, usize)],
		warnings: &[String],
		boot_elapsed: Duration,
	) -> Result<()> {
		let width = self.term_width();
		let clean_warnings: Vec<String> = warnings.iter().map(|w| sanitize_text(w)).collect();
		let lines = build_welcome_banner_lines(
			width,
			workspace,
			model,
			provider,
			native_tool_count,
			total_tool_count,
			mcp_connected,
			&clean_warnings,
			boot_elapsed,
		);
		let rows = render_plain_lines_to_rows(&lines, width);
		self.commit_rows(&rows)
	}

	pub fn commit_system_note(
		&mut self,
		title: &str,
		body_lines: Vec<Line<'static>>,
	) -> Result<()> {
		let width = self.term_width();

		let mut rows = self.separator();
		rows.extend(render_plain_lines_to_rows(&[note_title(title)], width));
		rows.extend(indented(&body_lines, 2, width));
		self.commit_rows(&rows)
	}

	/// A note short enough to be its own body: the title, then `rest` on the same row.
	pub fn commit_note_line(&mut self, title: &str, rest: Vec<Span<'static>>) -> Result<()> {
		let width = self.term_width();
		let mut line = note_title(title).spans;
		line.push(Span::raw("  "));
		line.extend(rest);

		let mut rows = self.separator();
		rows.extend(render_plain_lines_to_rows(&[Line::from(line)], width));
		self.commit_rows(&rows)
	}

	pub fn commit_error(&mut self, message: &str) -> Result<()> {
		let width = self.term_width();
		self.mascot.startle();
		let err = Style::default().fg(ACCENT_ERR);
		let clean = sanitize_text(message);
		let mut raw = clean.lines().map(str::to_string);
		let first = raw.next().unwrap_or_default();
		let header = Line::from(vec![
			Span::styled("× ", err.add_modifier(Modifier::BOLD)),
			Span::styled(first, err),
		]);

		let body: Vec<Line<'static>> = raw
			.map(|l| {
				if let Some(tip_body) = l.trim_start().strip_prefix("tip:") {
					Line::from(vec![
						Span::styled(
							"tip ",
							Style::default().fg(BRAND_CYAN).add_modifier(Modifier::BOLD),
						),
						Span::styled(tip_body.to_string(), Style::default().fg(TEXT_BODY)),
					])
				} else {
					Line::from(Span::styled(l, Style::default().fg(TEXT_MUTED)))
				}
			})
			.collect();

		let mut rows = self.separator();
		rows.extend(render_plain_lines_to_rows(&[header], width));
		rows.extend(indented(&body, 2, width));
		self.commit_rows(&rows)
	}

	pub fn commit_user_prompt(&mut self, prompt: &str) -> Result<()> {
		let width = self.term_width();
		let body: Vec<Line<'static>> = sanitize_text(prompt)
			.lines()
			.map(|l| {
				Line::from(Span::styled(
					l.to_string(),
					Style::default()
						.fg(TEXT_BRIGHT)
						.add_modifier(Modifier::BOLD),
				))
			})
			.collect();

		let mut rows = self.separator();
		let inner_w = width.saturating_sub(2).max(8);
		for (idx, content) in wrap_lines_to_rows(&body, inner_w).into_iter().enumerate() {
			let (gutter, style) = if idx == 0 {
				(
					"❯ ",
					Style::default().fg(BRAND_CYAN).add_modifier(Modifier::BOLD),
				)
			} else {
				("  ", Style::default())
			};
			rows.push(prepend_gutter(gutter, style, content));
		}
		self.commit_rows(&rows)
	}

	/// Reasoning only enters the transcript at full verbosity. Otherwise it streamed in the
	/// live region and that was the last of it; the turn footer still counts its tokens.
	pub fn commit_reasoning(&mut self, text: &str, verbosity: Verbosity) -> Result<()> {
		let trimmed = text.trim();
		if trimmed.is_empty() || verbosity != Verbosity::Full {
			return Ok(());
		}
		let width = self.term_width();
		let clean = sanitize_text(trimmed);
		let thinking = Style::default()
			.fg(THINK_VIOLET)
			.add_modifier(Modifier::ITALIC);

		let body: Vec<Line<'static>> = clean
			.lines()
			.map(|l| Line::from(Span::styled(l.to_string(), thinking)))
			.collect();

		let mut rows = self.separator();
		rows.extend(ruled_lines(&body, 2, width));
		self.commit_rows(&rows)
	}

	pub fn commit_tool_call(
		&mut self,
		name: &str,
		arguments: &Value,
		verbosity: Verbosity,
	) -> Result<()> {
		let width = self.term_width();
		let mut header = vec![
			Span::styled("● ", Style::default().fg(TOOL_GOLD)),
			Span::styled(
				name.to_string(),
				Style::default()
					.fg(TEXT_BRIGHT)
					.add_modifier(Modifier::BOLD),
			),
		];
		if verbosity != Verbosity::Full {
			let summary = compact_json_summary(
				arguments,
				match verbosity {
					Verbosity::Compact => 60,
					_ => 220,
				},
			);
			if !summary.is_empty() {
				header.push(Span::raw("  "));
				header.push(Span::styled(summary, Style::default().fg(TEXT_MUTED)));
			}
		}

		let mut rows = self.separator();
		rows.extend(ruled(render_plain_lines_to_rows(
			&[Line::from(header)],
			width.saturating_sub(RULE_COLS),
		)));
		if verbosity == Verbosity::Full {
			let mut lines = Vec::new();
			format_json_value(arguments, 0, &mut lines);
			rows.extend(ruled_lines(&lines, 2, width));
		}
		self.last_tool_name = Some(name.to_string());
		self.commit_rows(&rows)
	}

	pub fn commit_tool_result(
		&mut self,
		name: &str,
		is_error: bool,
		elapsed: Option<Duration>,
		body_lines: Vec<Line<'static>>,
		verbosity: Verbosity,
	) -> Result<()> {
		let width = self.term_width();
		let total_lines = body_lines.len();
		let dim = Style::default().fg(TEXT_DIM);

		// The tool is named again only when another call has been printed since, which
		// happens when a step runs several tools and the results arrive after every call.
		let mut head = vec![Span::styled(
			"  ↳ ",
			Style::default().fg(if is_error { ACCENT_ERR } else { TEXT_DIM }),
		)];
		if self.last_tool_name.as_deref() != Some(name) {
			head.push(Span::styled(
				format!("{name} "),
				Style::default().fg(TEXT_MUTED),
			));
		}
		head.push(Span::styled(
			match (elapsed.map(format_duration), total_lines) {
				(Some(d), 1) => format!("{d} · 1 line"),
				(Some(d), n) => format!("{d} · {n} lines"),
				(None, 1) => "1 line".to_string(),
				(None, n) => format!("{n} lines"),
			},
			dim,
		));

		let capped = match verbosity {
			Verbosity::Full => body_lines,
			Verbosity::Verbose => truncate_styled_lines(body_lines, VERBOSE_TOOL_MAX_LINES),
			Verbosity::Compact => truncate_styled_lines(body_lines, COMPACT_TOOL_MAX_LINES),
		};

		let mut rows = ruled(render_plain_lines_to_rows(
			&[Line::from(head)],
			width.saturating_sub(RULE_COLS),
		));
		rows.extend(ruled_lines(&capped, 4, width));
		self.commit_rows(&rows)
	}

	pub fn commit_assistant_markdown(&mut self, markdown: &str) -> Result<()> {
		let trimmed = markdown.trim_matches('\n');
		if trimmed.trim().is_empty() {
			return Ok(());
		}
		let width = self.term_width();
		let clean = sanitize_text(trimmed);
		let md_lines = markdown_to_owned_lines(&clean, width.saturating_sub(RULE_COLS));

		let mut rows = self.separator();
		rows.extend(ruled(render_plain_lines_to_rows(
			&md_lines,
			width.saturating_sub(RULE_COLS),
		)));
		self.commit_rows(&rows)
	}

	/// One dim line closing a turn. The session total lives on the status line.
	#[allow(clippy::too_many_arguments)]
	pub fn commit_turn_footer(
		&mut self,
		elapsed: Duration,
		input_tokens: Option<u64>,
		output_tokens: Option<u64>,
		reasoning_tokens: Option<u64>,
		total_tokens: Option<u64>,
		cached_tokens: Option<u64>,
		turn_cost: Option<f64>,
		note: Option<&str>,
	) -> Result<()> {
		let width = self.term_width();
		// A turn that landed on its own terms gets a nod and a border sweep; a warning
		// (cancelled, no usage metadata) only closes the line.
		if note.is_none() {
			self.mascot.please();
			self.sweep_at = Some(Instant::now());
		}
		let dim = Style::default().fg(TEXT_DIM);
		let mut spans = vec![
			Span::raw("  "),
			Span::styled(format_duration(elapsed), Style::default().fg(TEXT_MUTED)),
		];

		if let Some(inp) = input_tokens {
			spans.push(Span::styled(format!(" · in {}", format_tokens(inp)), dim));
		}
		if let Some(cached) = cached_tokens.filter(|&c| c > 0) {
			let total_in = cached + input_tokens.unwrap_or(0);
			let hit_pct = if total_in > 0 {
				((cached as f64 / total_in as f64) * 100.0).round() as u8
			} else {
				100
			};
			spans.push(Span::styled(format!(" · cache {hit_pct}%"), dim));
		}
		if let Some(out) = output_tokens {
			spans.push(Span::styled(format!(" · out {}", format_tokens(out)), dim));
		}
		if let Some(reas) = reasoning_tokens.filter(|&r| r > 0) {
			spans.push(Span::styled(
				format!(" · think {}", format_tokens(reas)),
				dim,
			));
		}
		if input_tokens.is_none()
			&& output_tokens.is_none()
			&& let Some(tot) = total_tokens
		{
			spans.push(Span::styled(format!(" · {tot} tok"), dim));
		}
		if let Some(cost) = turn_cost {
			spans.push(Span::styled(
				format!(" · ${cost:.4}"),
				Style::default().fg(TEXT_MUTED),
			));
		}
		if let Some(extra) = note {
			spans.push(Span::styled(
				format!(" · {extra}"),
				Style::default().fg(ACCENT_WARN),
			));
		}

		let mut rows = self.separator();
		rows.extend(render_plain_lines_to_rows(&[Line::from(spans)], width));
		self.commit_rows(&rows)
	}

	/// A blank row when the transcript does not already end on one.
	fn separator(&self) -> Vec<Vec<Cell>> {
		let session = self.workbench.output_session();
		if self.workbench.transcript_ends_blank(session) {
			Vec::new()
		} else {
			vec![Vec::new()]
		}
	}
}

/// The `· title` that opens a note.
fn note_title(title: &str) -> Line<'static> {
	Line::from(vec![
		Span::styled("· ", Style::default().fg(TEXT_DIM)),
		Span::styled(
			sanitize_text(title),
			Style::default().fg(TEXT_MUTED).add_modifier(Modifier::BOLD),
		),
	])
}

/// The gutter rule the agent's rows stand behind, and how many columns it takes.
pub(crate) const RULE: &str = "│ ";
pub(crate) const RULE_COLS: u16 = 2;

/// Put `rows` behind the gutter rule. A blank row keeps the rule alone, so the rule runs
/// unbroken through a turn.
fn ruled(rows: Vec<Vec<Cell>>) -> Vec<Vec<Cell>> {
	let rule = Style::default().fg(BORDER_DIM);
	rows.into_iter()
		.map(|row| prepend_gutter(RULE, rule, row))
		.collect()
}

/// Wrap `lines` into rows for the ruled column and indent every row by `cols` blank columns.
fn ruled_lines(lines: &[Line<'static>], cols: u16, width: u16) -> Vec<Vec<Cell>> {
	ruled(indented(lines, cols, width.saturating_sub(RULE_COLS)))
}

/// Wrap `lines` into rows
fn indented(lines: &[Line<'static>], cols: u16, width: u16) -> Vec<Vec<Cell>> {
	let inner = width.saturating_sub(cols).max(8);
	let pad = " ".repeat(usize::from(cols));
	wrap_lines_to_rows(lines, inner)
		.into_iter()
		.map(|row| prepend_gutter(&pad, Style::default(), row))
		.collect()
}
