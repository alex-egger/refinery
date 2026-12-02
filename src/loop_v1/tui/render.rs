//! Live viewport preview rendering, Markdown conversion, gutter layout, and safe line wrapping.
//!
//! Submodules:
//! - [`tool_output`]: Structured JSON & plain-text tool result syntax highlighting (`LINE#HASH` anchors).

mod tool_output;

pub use tool_output::format_tool_result_lines;
pub(crate) use tool_output::{compact_json_summary, format_json_value};

use ratatui::{
	buffer::{Buffer, Cell},
	layout::Rect,
	style::{Color, Modifier, Style},
	text::{Line, Span, Text},
	widgets::{Paragraph, Widget, Wrap},
};

use super::{
	state::{LivePart, SPINNER_FRAMES, TurnUiState, format_duration},
	theme::{
		ACCENT_WARN, BRAND_CYAN, BRAND_INDIGO, BRAND_VIOLET, SUBAGENT_BADGE, TEXT_BODY,
		TEXT_DIM, TEXT_MUTED, smooth_progress_bar,
	},
};

pub(crate) fn build_live_preview_rows(
	turn: &TurnUiState,
	width: u16,
	max_rows: usize,
	tick: usize,
) -> Vec<Vec<Cell>> {
	if max_rows == 0 {
		return Vec::new();
	}

	let (header, body, gutter_color) = match &turn.live {
		LivePart::None => {
			let records = crate::loop_v1::tools::delegate::list_subagent_records();
			let running: Vec<_> = records.iter().filter(|r| r.status == "running").collect();
			let queued: Vec<_> = records.iter().filter(|r| r.status == "queued").collect();
			if !running.is_empty() || !queued.is_empty() {
				let spinner = SPINNER_FRAMES[tick % SPINNER_FRAMES.len()];
				let queued_suffix = if !queued.is_empty() {
					format!(" · {} queued", queued.len())
				} else {
					String::new()
				};
				let hdr = Line::from(vec![
					Span::styled(
						format!("⚡ {spinner} orchestrator fan-out "),
						Style::default()
							.fg(SUBAGENT_BADGE)
							.add_modifier(Modifier::BOLD),
					),
					Span::styled(
						format!("({} active{})", running.len(), queued_suffix),
						Style::default().fg(TEXT_DIM),
					),
				]);
				let mut lines = Vec::new();
				for r in running.iter().chain(queued.iter()).take(6) {
					let short_model = r.model.rsplit('/').next().unwrap_or(&r.model);
					let stat_style = if r.status == "running" {
						Style::default()
							.fg(ACCENT_WARN)
							.add_modifier(Modifier::BOLD)
					} else {
						Style::default().fg(TEXT_DIM)
					};
					lines.push(Line::from(vec![
						Span::styled(
							format!("  [#{}] ", r.id),
							Style::default()
								.fg(SUBAGENT_BADGE)
								.add_modifier(Modifier::BOLD),
						),
						Span::styled(
							format!("{:<8} ", r.role),
							Style::default().fg(BRAND_INDIGO),
						),
						Span::styled(
							format!("{:<14} ", short_model),
							Style::default().fg(TEXT_BODY),
						),
						Span::styled(r.status.clone(), stat_style),
					]));
					let prompt_preview = r.prompt.lines().next().unwrap_or("").trim();
					let preview_clipped: String = prompt_preview.chars().take(60).collect();
					lines.push(Line::from(vec![
						Span::styled("       ↳ ", Style::default().fg(TEXT_DIM)),
						Span::styled(
							format!("\"{preview_clipped}\""),
							Style::default().fg(TEXT_MUTED),
						),
					]));
				}
				lines.push(Line::from(Span::styled(
					"  (💡 /tasks steer <id> <msg> · /tasks cancel <id> · /tasks result <id>)",
					Style::default().fg(TEXT_DIM).add_modifier(Modifier::ITALIC),
				)));
				(hdr, lines, SUBAGENT_BADGE)
			} else if !turn.active_tools.is_empty() {
				let spinner = SPINNER_FRAMES[tick % SPINNER_FRAMES.len()];
				let hdr = Line::from(vec![
					Span::styled(
						format!("⚙ {spinner} executing tool(s) "),
						Style::default()
							.fg(ACCENT_WARN)
							.add_modifier(Modifier::BOLD),
					),
					Span::styled(
						format!("({} active)", turn.active_tools.len()),
						Style::default().fg(TEXT_DIM),
					),
				]);
				let mut lines = Vec::new();
				for t in &turn.active_tools {
					let elapsed = format_duration(t.started_at.elapsed());
					lines.push(Line::from(vec![
						Span::styled(
							format!("  • {} ", t.name),
							Style::default().fg(TEXT_BODY).add_modifier(Modifier::BOLD),
						),
						Span::styled(format!("({elapsed})"), Style::default().fg(TEXT_MUTED)),
					]));
				}
				(hdr, lines, ACCENT_WARN)
			} else {
				return Vec::new();
			}
		}
		LivePart::Reasoning { text } => {
			if text.trim().is_empty() {
				return Vec::new();
			}
			let clean = sanitize_text(text.trim_matches('\n'));
			let lines: Vec<Line<'static>> = clean
				.split('\n')
				.map(|l| {
					Line::from(Span::styled(
						l.to_string(),
						Style::default()
							.fg(TEXT_MUTED)
							.add_modifier(Modifier::ITALIC),
					))
				})
				.collect();
			let hdr = Line::from(vec![
				Span::styled(
					"💭 reasoning ",
					Style::default()
						.fg(BRAND_VIOLET)
						.add_modifier(Modifier::BOLD),
				),
				Span::styled("(streaming…)", Style::default().fg(TEXT_DIM)),
			]);
			(hdr, lines, BRAND_VIOLET)
		}
		LivePart::ToolArgs { name, json } => {
			let clean = sanitize_text(json.trim());
			let lines: Vec<Line<'static>> = if clean.is_empty() {
				vec![Line::from(Span::styled(
					"preparing arguments…",
					Style::default().fg(TEXT_DIM),
				))]
			} else {
				clean
					.split('\n')
					.map(|l| {
						Line::from(Span::styled(l.to_string(), Style::default().fg(TEXT_BODY)))
					})
					.collect()
			};
			let label = if name.is_empty() {
				"tool_call"
			} else {
				name.as_str()
			};
			let hdr = Line::from(vec![
				Span::styled(
					format!("⚙ {label} "),
					Style::default()
						.fg(ACCENT_WARN)
						.add_modifier(Modifier::BOLD),
				),
				Span::styled("(streaming args…)", Style::default().fg(TEXT_DIM)),
			]);
			(hdr, lines, ACCENT_WARN)
		}
		LivePart::Text { markdown } => {
			if markdown.trim().is_empty() {
				return Vec::new();
			}
			let clean = sanitize_text(markdown.trim_matches('\n'));
			let lines = markdown_to_owned_lines(&clean);
			let hdr = Line::from(vec![
				Span::styled(
					"✦ assistant ",
					Style::default().fg(BRAND_CYAN).add_modifier(Modifier::BOLD),
				),
				Span::styled("(streaming…)", Style::default().fg(TEXT_DIM)),
			]);
			(hdr, lines, BRAND_CYAN)
		}
		LivePart::Backoff {
			label,
			provider,
			summary,
			attempt,
			max_attempts,
			remaining,
			total,
		} => {
			let prov_suffix = provider
				.as_deref()
				.map(|p| format!(" · via {p}"))
				.unwrap_or_default();
			let hdr = Line::from(vec![
				Span::styled(
					format!("⏳ {label} "),
					Style::default()
						.fg(ACCENT_WARN)
						.add_modifier(Modifier::BOLD),
				),
				Span::styled(
					format!("(retry {attempt}/{max_attempts}{prov_suffix})"),
					Style::default().fg(TEXT_MUTED),
				),
			]);

			let total_s = total.as_secs_f32().max(0.001);
			let rem_s = remaining.as_secs_f32();
			let ratio = (1.0 - (rem_s / total_s)).clamp(0.0, 1.0);
			let bar_w = (width.saturating_sub(36) as usize).clamp(10, 34);

			let mut bar_spans = smooth_progress_bar(bar_w, ratio, tick);
			bar_spans.push(Span::styled(
				format!("  {rem_s:.1}s left"),
				Style::default().fg(TEXT_BODY).add_modifier(Modifier::BOLD),
			));
			bar_spans.push(Span::styled(
				"  (Alt+R retry now · Esc cancel)",
				Style::default().fg(TEXT_DIM),
			));

			let lines = vec![
				Line::from(bar_spans),
				Line::from(Span::styled(
					sanitize_text(summary),
					Style::default().fg(TEXT_MUTED),
				)),
			];
			(hdr, lines, ACCENT_WARN)
		}
	};

	let inner_w = width.saturating_sub(2).max(8);
	let hdr_rows = wrap_lines_to_rows(&[header], inner_w);
	let body_rows = wrap_lines_to_rows(&body, inner_w);

	let mut out = Vec::new();
	for row in hdr_rows {
		out.push(prepend_gutter(
			"╭ ",
			Style::default()
				.fg(gutter_color)
				.add_modifier(Modifier::BOLD),
			row,
		));
	}

	let body_budget = max_rows.saturating_sub(out.len()).max(1);
	let skip = body_rows.len().saturating_sub(body_budget);
	for row in body_rows.into_iter().skip(skip) {
		out.push(prepend_gutter("│ ", Style::default().fg(gutter_color), row));
	}

	out.truncate(max_rows);
	out
}

pub(crate) fn truncate_styled_lines(
	mut lines: Vec<Line<'static>>,
	max_lines: usize,
) -> Vec<Line<'static>> {
	if lines.len() > max_lines {
		let omitted = lines.len() - max_lines;
		lines.truncate(max_lines);
		lines.push(Line::from(Span::styled(
			format!("… (+{omitted} more lines — use `/v full` to show unlimited output)"),
			Style::default().fg(TEXT_DIM).add_modifier(Modifier::ITALIC),
		)));
	}
	lines
}

pub(crate) fn sanitize_text(s: &str) -> String {
	s.replace("\r\n", "\n")
		.replace('\r', "")
		.replace('\t', "    ")
}

pub(crate) fn markdown_to_owned_lines(md: &str) -> Vec<Line<'static>> {
	let borrowed: Text<'_> = tui_markdown::from_str(md);
	borrowed
		.lines
		.into_iter()
		.map(|line| {
			let owned_spans: Vec<Span<'static>> = line
				.spans
				.into_iter()
				.map(|sp| Span::styled(sp.content.into_owned(), sp.style))
				.collect();
			let mut owned_line = Line::from(owned_spans).style(line.style);
			if let Some(align) = line.alignment {
				owned_line = owned_line.alignment(align);
			}
			owned_line
		})
		.collect()
}

pub(crate) fn render_plain_lines_to_rows(
	lines: &[Line<'static>],
	width: u16,
) -> Vec<Vec<Cell>> {
	wrap_lines_to_rows(lines, width.max(8))
}

pub(crate) fn render_gutter_block(
	width: u16,
	header: Option<Line<'static>>,
	body: &[Line<'static>],
	gutter: &str,
	gutter_style: Style,
	leading_blank: bool,
) -> Vec<Vec<Cell>> {
	let gutter_cols = gutter.chars().count() as u16;
	let inner_w = width.saturating_sub(gutter_cols).max(8);

	let mut out = Vec::new();
	if leading_blank {
		out.push(Vec::new());
	}

	if let Some(hdr) = header {
		for row in wrap_lines_to_rows(&[hdr], width.max(8)) {
			out.push(row);
		}
	}

	for row in wrap_lines_to_rows(body, inner_w) {
		out.push(prepend_gutter(gutter, gutter_style, row));
	}

	out
}

pub(crate) fn prepend_gutter(gutter: &str, style: Style, mut content: Vec<Cell>) -> Vec<Cell> {
	let mut row = Vec::with_capacity(gutter.chars().count() + content.len());
	for ch in gutter.chars() {
		let mut cell = Cell::default();
		let mut buf = [0u8; 4];
		cell.set_symbol(ch.encode_utf8(&mut buf)).set_style(style);
		row.push(cell);
	}
	row.append(&mut content);
	row
}

/// Safely wraps logical `Line`s one-by-one into `Cell` rows without risking
/// Ratatui `Rect` `u16::MAX` area overflow on wide terminals or huge outputs.
pub(crate) fn wrap_lines_to_rows(lines: &[Line<'static>], width: u16) -> Vec<Vec<Cell>> {
	let w = width.max(4);
	let safe_max_h = (32_768u32 / u32::from(w)).clamp(2, 512) as u16;
	let mut all_rows = Vec::with_capacity(lines.len());

	for line in lines {
		let line_w = line.width();
		if line_w == 0 {
			all_rows.push(Vec::new());
			continue;
		}

		let est_h =
			((line_w / usize::from(w) + 1) * 2 + 2).min(usize::from(safe_max_h)) as u16;
		let rect = Rect::new(0, 0, w, est_h);
		let mut buf = Buffer::empty(rect);
		Paragraph::new(vec![line.clone()])
			.wrap(Wrap { trim: false })
			.render(rect, &mut buf);

		let mut last_non_empty = 0u16;
		for y in 0..est_h {
			if row_has_content(&buf, y, w) {
				last_non_empty = y;
			}
		}

		for y in 0..=last_non_empty {
			let mut last_col = 0u16;
			let mut any = false;
			for x in 0..w {
				let c = &buf[(x, y)];
				if c.symbol() != " " || c.bg != Color::Reset || c.modifier != Modifier::empty()
				{
					last_col = x;
					any = true;
				}
			}
			if any {
				let row: Vec<Cell> = (0..=last_col).map(|x| buf[(x, y)].clone()).collect();
				all_rows.push(row);
			} else {
				all_rows.push(Vec::new());
			}
		}
	}

	all_rows
}

fn row_has_content(buf: &Buffer, y: u16, width: u16) -> bool {
	(0..width).any(|x| {
		let c = &buf[(x, y)];
		c.symbol() != " " || c.bg != Color::Reset || c.modifier != Modifier::empty()
	})
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::loop_v1::tui::state::ActiveTool;
	use std::time::Instant;

	#[test]
	fn live_preview_empty_when_no_active_parts() {
		let turn = TurnUiState::new();
		let rows = build_live_preview_rows(&turn, 80, 10, 0);
		assert!(rows.is_empty());
	}

	#[test]
	fn live_preview_renders_active_tools_when_live_none() {
		let mut turn = TurnUiState::new();
		turn.active_tools.push(ActiveTool {
			id: "call_123".to_string(),
			name: "patch_lines".to_string(),
			started_at: Instant::now(),
		});

		let rows = build_live_preview_rows(&turn, 80, 10, 0);
		assert!(!rows.is_empty());
	}
}
