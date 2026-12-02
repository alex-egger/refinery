//! Permanent scrollback block formatters (`commit_*` methods on [`InlineTui`]).

use std::time::Duration;

use ratatui::{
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
		render_gutter_block, render_plain_lines_to_rows, sanitize_text, truncate_styled_lines,
		wrap_lines_to_rows,
	},
	state::{COMPACT_TOOL_MAX_LINES, VERBOSE_TOOL_MAX_LINES, format_duration},
	theme::{
		ACCENT_ERR, ACCENT_OK, ACCENT_WARN, BORDER_DIM, BRAND_CYAN, BRAND_VIOLET, TEXT_BODY,
		TEXT_BRIGHT, TEXT_DIM, TEXT_MUTED, format_tokens,
	},
};

impl InlineTui {
	#[allow(clippy::too_many_arguments)]
	pub fn commit_banner(
		&mut self,
		workspace: &str,
		model: &str,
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
		let header = Line::from(vec![
			Span::styled("╭─ ", Style::default().fg(BRAND_CYAN)),
			Span::styled(
				format!("◆ {title}"),
				Style::default().fg(BRAND_CYAN).add_modifier(Modifier::BOLD),
			),
		]);
		let rows = render_gutter_block(
			width,
			Some(header),
			&body_lines,
			"│ ",
			Style::default().fg(BRAND_CYAN),
			true,
		);
		self.commit_rows(&rows)
	}

	pub fn commit_error(&mut self, message: &str) -> Result<()> {
		let width = self.term_width();
		let header = Line::from(vec![
			Span::styled("╭─ ", Style::default().fg(ACCENT_ERR)),
			Span::styled(
				"✗ error",
				Style::default().fg(ACCENT_ERR).add_modifier(Modifier::BOLD),
			),
		]);
		let body: Vec<Line<'static>> = sanitize_text(message)
			.split('\n')
			.map(|l| {
				if let Some(tip_body) = l.trim_start().strip_prefix("tip:") {
					Line::from(vec![
						Span::styled(
							"💡 tip:",
							Style::default().fg(BRAND_CYAN).add_modifier(Modifier::BOLD),
						),
						Span::styled(tip_body.to_string(), Style::default().fg(TEXT_BODY)),
					])
				} else {
					Line::from(Span::styled(l.to_string(), Style::default().fg(ACCENT_ERR)))
				}
			})
			.collect();
		let rows = render_gutter_block(
			width,
			Some(header),
			&body,
			"│ ",
			Style::default().fg(ACCENT_ERR),
			true,
		);
		self.commit_rows(&rows)
	}

	pub fn commit_user_prompt(&mut self, prompt: &str) -> Result<()> {
		let width = self.term_width();
		let body: Vec<Line<'static>> = sanitize_text(prompt)
			.split('\n')
			.map(|l| {
				Line::from(Span::styled(
					l.to_string(),
					Style::default()
						.fg(TEXT_BRIGHT)
						.add_modifier(Modifier::BOLD),
				))
			})
			.collect();

		let mut rows = Vec::new();
		rows.push(Vec::new());
		let inner_w = width.saturating_sub(2).max(8);
		let content_rows = wrap_lines_to_rows(&body, inner_w);
		for (idx, content) in content_rows.into_iter().enumerate() {
			let gutter = if idx == 0 { "❯ " } else { "┃ " };
			rows.push(prepend_gutter(
				gutter,
				Style::default().fg(BRAND_CYAN).add_modifier(Modifier::BOLD),
				content,
			));
		}
		self.commit_rows(&rows)
	}

	pub fn commit_reasoning(&mut self, text: &str, verbosity: Verbosity) -> Result<()> {
		let trimmed = text.trim();
		if trimmed.is_empty() {
			return Ok(());
		}
		let width = self.term_width();
		let clean = sanitize_text(trimmed);
		let raw_lines: Vec<&str> = clean.split('\n').collect();
		let line_count = raw_lines.len();
		let char_count = clean.chars().count();

		let header = Line::from(vec![
			Span::styled("╭─ ", Style::default().fg(BRAND_VIOLET)),
			Span::styled(
				"💭 reasoning",
				Style::default()
					.fg(BRAND_VIOLET)
					.add_modifier(Modifier::BOLD),
			),
			Span::styled(
				format!(
					" ({line_count} lines · {} chars)",
					format_tokens(char_count as u64)
				),
				Style::default().fg(TEXT_DIM),
			),
		]);

		let body: Vec<Line<'static>> = match verbosity {
			Verbosity::Compact => {
				let preview = raw_lines.last().map(|s| s.trim()).unwrap_or_default();
				vec![Line::from(Span::styled(
					format!("… {preview}"),
					Style::default().fg(TEXT_DIM).add_modifier(Modifier::ITALIC),
				))]
			}
			Verbosity::Verbose | Verbosity::Full => raw_lines
				.into_iter()
				.map(|l| {
					Line::from(Span::styled(
						l.to_string(),
						Style::default()
							.fg(TEXT_MUTED)
							.add_modifier(Modifier::ITALIC),
					))
				})
				.collect(),
		};

		let rows = render_gutter_block(
			width,
			Some(header),
			&body,
			"│ ",
			Style::default().fg(BRAND_VIOLET),
			true,
		);
		self.commit_rows(&rows)
	}

	pub fn commit_tool_call(
		&mut self,
		call_id: &str,
		name: &str,
		arguments: &Value,
		verbosity: Verbosity,
	) -> Result<()> {
		let width = self.term_width();
		let short_id: String = call_id.chars().take(12).collect();
		let header = Line::from(vec![
			Span::styled("╭─ ", Style::default().fg(ACCENT_WARN)),
			Span::styled(
				format!("⚙ {name}"),
				Style::default()
					.fg(ACCENT_WARN)
					.add_modifier(Modifier::BOLD),
			),
			Span::styled(
				if short_id.is_empty() {
					String::new()
				} else {
					format!(" [{short_id}]")
				},
				Style::default().fg(TEXT_DIM),
			),
		]);

		let body = match verbosity {
			Verbosity::Compact => vec![Line::from(Span::styled(
				compact_json_summary(arguments, 120),
				Style::default().fg(TEXT_MUTED),
			))],
			Verbosity::Verbose => {
				let mut lines = Vec::new();
				format_json_value(arguments, 0, &mut lines);
				truncate_styled_lines(lines, VERBOSE_TOOL_MAX_LINES)
			}
			Verbosity::Full => {
				let mut lines = Vec::new();
				format_json_value(arguments, 0, &mut lines);
				lines
			}
		};

		let rows = render_gutter_block(
			width,
			Some(header),
			&body,
			"│ ",
			Style::default().fg(ACCENT_WARN),
			true,
		);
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
		let accent = if is_error { ACCENT_ERR } else { ACCENT_OK };
		let icon = if is_error { "✗" } else { "✓" };
		let total_lines = body_lines.len();
		let timing = elapsed
			.map(format_duration)
			.map(|d| format!(" · {d}"))
			.unwrap_or_default();

		let header = Line::from(vec![
			Span::styled("├─ ", Style::default().fg(accent)),
			Span::styled(
				format!("{icon} {name}"),
				Style::default().fg(accent).add_modifier(Modifier::BOLD),
			),
			Span::styled(
				format!(" ({total_lines} lines{timing})"),
				Style::default().fg(TEXT_DIM),
			),
		]);

		let capped = match verbosity {
			Verbosity::Full => body_lines,
			Verbosity::Verbose => truncate_styled_lines(body_lines, VERBOSE_TOOL_MAX_LINES),
			Verbosity::Compact => truncate_styled_lines(body_lines, COMPACT_TOOL_MAX_LINES),
		};

		let rows = render_gutter_block(
			width,
			Some(header),
			&capped,
			"│ ",
			Style::default().fg(accent),
			false,
		);
		self.commit_rows(&rows)
	}

	pub fn commit_assistant_markdown(&mut self, markdown: &str) -> Result<()> {
		let trimmed = markdown.trim_matches('\n');
		if trimmed.trim().is_empty() {
			return Ok(());
		}
		let width = self.term_width();
		let clean = sanitize_text(trimmed);
		let md_lines = markdown_to_owned_lines(&clean);

		let header = Line::from(vec![
			Span::styled("╭─ ", Style::default().fg(BRAND_CYAN)),
			Span::styled(
				"✦ assistant",
				Style::default().fg(BRAND_CYAN).add_modifier(Modifier::BOLD),
			),
		]);

		let rows = render_gutter_block(
			width,
			Some(header),
			&md_lines,
			"│ ",
			Style::default().fg(BRAND_CYAN),
			true,
		);
		self.commit_rows(&rows)
	}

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
		session_cost: f64,
		note: Option<&str>,
	) -> Result<()> {
		let width = self.term_width();
		let mut spans = vec![
			Span::styled("╰─ ", Style::default().fg(BORDER_DIM)),
			Span::styled(format_duration(elapsed), Style::default().fg(TEXT_BODY)),
		];

		if let Some(inp) = input_tokens {
			spans.push(Span::styled(
				format!(" · in {}", format_tokens(inp)),
				Style::default().fg(TEXT_DIM),
			));
		}
		if let Some(cached) = cached_tokens.filter(|&c| c > 0) {
			let total_in = cached + input_tokens.unwrap_or(0);
			let hit_pct = if total_in > 0 {
				((cached as f64 / total_in as f64) * 100.0).round() as u8
			} else {
				100
			};
			spans.push(Span::styled(
				format!(" · cache {hit_pct}% ({})", format_tokens(cached)),
				Style::default().fg(ACCENT_OK).add_modifier(Modifier::BOLD),
			));
		}
		if let Some(out) = output_tokens {
			spans.push(Span::styled(
				format!(" · out {}", format_tokens(out)),
				Style::default().fg(TEXT_DIM),
			));
		}
		if let Some(reas) = reasoning_tokens.filter(|&r| r > 0) {
			spans.push(Span::styled(
				format!(" · think {}", format_tokens(reas)),
				Style::default().fg(TEXT_DIM),
			));
		}
		if input_tokens.is_none()
			&& output_tokens.is_none()
			&& let Some(tot) = total_tokens
		{
			spans.push(Span::styled(
				format!(" · {} tok", format_tokens(tot)),
				Style::default().fg(TEXT_DIM),
			));
		}
		if let Some(cost) = turn_cost {
			spans.push(Span::styled(
				format!(" · ${cost:.5} (session ${session_cost:.5})"),
				Style::default().fg(ACCENT_OK),
			));
		}
		if let Some(extra) = note {
			spans.push(Span::styled(
				format!(" · {extra}"),
				Style::default().fg(ACCENT_WARN),
			));
		}

		let rows = render_plain_lines_to_rows(&[Line::from(spans)], width);
		self.commit_rows(&rows)
	}
}
