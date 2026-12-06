//! Live region rendering, Markdown conversion, and safe line wrapping.
//!
//! Submodules:
//! - [`tool_output`]: Structured JSON & plain-text tool result syntax highlighting (`LINE#HASH` anchors).

mod tool_output;

pub use tool_output::format_tool_result_lines;
pub(crate) use tool_output::{compact_json_summary, format_json_value};

use std::time::Duration;

use ratatui::{
	buffer::{Buffer, Cell},
	layout::Rect,
	style::{Color, Modifier, Style},
	text::{Line, Span, Text},
	widgets::{Paragraph, Widget, Wrap},
};

use super::{
	scrollback::{RULE, RULE_COLS},
	state::{LivePart, TurnUiState, format_duration},
	theme::{
		ACCENT_WARN, BORDER_DIM, BRAND_CYAN, MarkdownStyles, TEXT_BODY, TEXT_BRIGHT, TEXT_DIM,
		TEXT_MUTED, THINK_VIOLET, TOOL_GOLD, format_tokens, smooth_progress_bar,
	},
};

/// The first line of `text`, cut to `max_chars` with an ellipsis when it was longer.
fn first_line(text: &str, max_chars: usize) -> String {
	let line = text.lines().next().unwrap_or("").trim();
	let mut chars = line.chars();
	let kept: String = chars.by_ref().take(max_chars).collect();
	if chars.next().is_some() {
		format!("{kept}…")
	} else {
		kept
	}
}

/// Rows for the live region while a turn runs. They are drawn without any frame so they look
/// the same as the transcript rows they become once the part completes: every row stands behind
/// the gutter rule. `lead` rows are kept when space is short; only the tail of the indented
/// `detail` follows them. Text that is still arriving ends in a blinking caret.
pub(crate) fn build_live_preview_rows(
	turn: &TurnUiState,
	width: u16,
	max_rows: usize,
	tick: usize,
) -> Vec<Vec<Cell>> {
	if max_rows == 0 {
		return Vec::new();
	}
	// The gutter rule takes the first two columns.
	let width = width.saturating_sub(RULE_COLS);

	let accent = Style::default().fg(BRAND_CYAN).add_modifier(Modifier::BOLD);
	let dim = Style::default().fg(TEXT_DIM);
	let muted = Style::default().fg(TEXT_MUTED);
	let body = Style::default().fg(TEXT_BODY);
	let thinking = Style::default()
		.fg(THINK_VIOLET)
		.add_modifier(Modifier::ITALIC);

	let (lead, detail): (Vec<Line<'static>>, Vec<Line<'static>>) = match &turn.live {
		LivePart::None => {
			let records = crate::loop_v1::swarm::delegate::list_subagent_records();
			let live: Vec<_> = records
				.iter()
				.filter(|r| matches!(r.status.as_str(), "running" | "queued"))
				.collect();
			if live.is_empty() {
				// Tool activity and the phase are already on the status line.
				return Vec::new();
			}
			let running = live.iter().filter(|r| r.status == "running").count();
			let queued = live.len() - running;
			let head = Line::from(vec![
				Span::styled("● ", Style::default().fg(TOOL_GOLD)),
				Span::styled(
					match (running, queued) {
						(0, 1) => "1 subagent queued".to_string(),
						(0, q) => format!("{q} subagents queued"),
						(1, 0) => "1 subagent running".to_string(),
						(n, 0) => format!("{n} subagents running"),
						(n, q) => format!("{n} subagents running · {q} queued"),
					},
					body,
				),
			]);

			// One line of live telemetry per subagent, then the first line of its prompt.
			let preview_cap = usize::from(width).saturating_sub(8).clamp(20, 100);
			let mut rows = Vec::new();
			for r in live.iter().take(6) {
				let short_model = r.model.rsplit('/').next().unwrap_or(&r.model);
				rows.push(Line::from(vec![
					Span::styled(format!("  #{:<4} ", r.id), dim),
					Span::styled(format!("{:<10} ", r.role), body),
					Span::styled(format!("{:<14} ", short_model), muted),
					Span::styled(
						r.status.clone(),
						if r.status == "running" { accent } else { muted },
					),
					Span::styled(format!(" · turn {}", r.turns_used.max(1)), dim),
					Span::styled(
						format!(
							" · {}",
							format_duration(Duration::from_millis(r.elapsed_ms))
						),
						dim,
					),
					Span::styled(format!(" · {} tok", format_tokens(r.tokens_used)), dim),
				]));
				rows.push(Line::from(vec![
					Span::styled("     ", dim),
					Span::styled(first_line(&r.prompt, preview_cap), muted),
				]));
			}
			(vec![head], rows)
		}
		LivePart::Reasoning { text } => {
			// Only the last rows of a long think stream; the row cap below trims the rest
			// once the lines have wrapped.
			const KEPT_LINES: usize = 12;
			let clean = sanitize_text(text.trim_matches('\n'));
			let lines: Vec<&str> = clean.lines().collect();
			let hidden = lines.len().saturating_sub(KEPT_LINES);
			let rows = lines[hidden..]
				.iter()
				.enumerate()
				.map(|(idx, l)| {
					let lead = if idx == 0 && hidden > 0 { "… " } else { "" };
					Line::from(Span::styled(format!("{lead}{l}"), thinking))
				})
				.collect();
			(Vec::new(), rows)
		}
		LivePart::ToolArgs { name, json } => {
			let label = if name.is_empty() {
				"tool call"
			} else {
				name.as_str()
			};
			let preview = match serde_json::from_str::<serde_json::Value>(json) {
				Ok(args) => compact_json_summary(&args, 220),
				Err(_) => streaming_json_preview(json, 220),
			};
			let mut head = vec![
				Span::styled("● ", Style::default().fg(TOOL_GOLD)),
				Span::styled(
					label.to_string(),
					Style::default()
						.fg(TEXT_BRIGHT)
						.add_modifier(Modifier::BOLD),
				),
			];
			if !preview.is_empty() {
				head.push(Span::raw("  "));
				head.push(Span::styled(preview, muted));
			}
			(vec![Line::from(head)], Vec::new())
		}
		LivePart::Text { markdown } => {
			if markdown.trim().is_empty() {
				return Vec::new();
			}
			let clean = sanitize_text(markdown.trim_matches('\n'));
			(Vec::new(), markdown_to_owned_lines(&clean, width))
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
			let via = provider
				.as_deref()
				.map(|p| format!(" · {p}"))
				.unwrap_or_default();
			let head = Line::from(vec![
				Span::styled(
					format!("▲ retry {attempt}/{max_attempts}"),
					Style::default()
						.fg(ACCENT_WARN)
						.add_modifier(Modifier::BOLD),
				),
				Span::styled(format!(" · {label}{via}"), muted),
			]);
			let total_s = total.as_secs_f32().max(0.001);
			let ratio = (1.0 - (remaining.as_secs_f32() / total_s)).clamp(0.0, 1.0);
			let bar_w = usize::from(width.saturating_sub(44)).clamp(10, 34);

			let mut bar = smooth_progress_bar(bar_w, ratio);
			bar.push(Span::styled(
				format!("  {:.1}s left", remaining.as_secs_f32()),
				muted,
			));
			bar.push(Span::styled("   alt+r retry now · esc cancel", dim));

			(
				vec![head],
				vec![
					Line::from(bar),
					Line::from(Span::styled(sanitize_text(summary), dim)),
				],
			)
		}
	};

	let mut out = render_plain_lines_to_rows(&lead, width);
	let lead_rows = out.len();
	// Detail under a lead row is indented; streaming prose has no lead and sits where the
	// transcript will put it, so nothing shifts when the part is committed.
	let indent = if lead_rows == 0 { 0 } else { 2 };
	let detail_rows = wrap_lines_to_rows(&detail, width.saturating_sub(indent).max(8))
		.into_iter()
		.map(|row| {
			if indent == 0 {
				row
			} else {
				prepend_gutter("  ", Style::default(), row)
			}
		})
		.collect::<Vec<_>>();
	// Reasoning keeps to a few rows whatever its lines wrap to; everything else takes the room.
	const THINKING_ROWS: usize = 3;
	let room = max_rows.saturating_sub(lead_rows);
	let keep = if matches!(turn.live, LivePart::Reasoning { .. }) {
		room.min(THINKING_ROWS)
	} else {
		room
	};
	let skip = detail_rows.len().saturating_sub(keep);
	out.extend(detail_rows.into_iter().skip(skip));
	out.truncate(max_rows);

	// A caret at the end of arriving text. It blinks, so a pause in the stream still reads as live.
	let caret = match &turn.live {
		LivePart::Text { .. } => Some(BRAND_CYAN),
		LivePart::Reasoning { .. } => Some(THINK_VIOLET),
		LivePart::ToolArgs { .. } => Some(TOOL_GOLD),
		_ => None,
	};
	if let Some(color) = caret
		&& tick % CARET_PERIOD < CARET_ON
		&& let Some(last) = out.iter_mut().rev().find(|row| !row.is_empty())
	{
		let mut caret = Cell::new("▍");
		caret.set_fg(color);
		last.push(caret);
	}
	let rule = Style::default().fg(BORDER_DIM);
	out.into_iter()
		.map(|row| prepend_gutter(RULE, rule, row))
		.collect()
}

/// How many frames a caret's blink lasts, and how many of them it is lit. At one frame per 33 ms
/// that is a blink a little faster than half a second.
const CARET_PERIOD: usize = 15;
const CARET_ON: usize = 9;

/// Arguments that are still arriving, shown roughly as they will read once parsed.
fn streaming_json_preview(json: &str, max_chars: usize) -> String {
	let flat = json.replace(['{', '}'], "");
	let spaced = flat.replace("\":", "\": ").replace(",\"", ", \"");
	spaced.chars().take(max_chars).collect()
}

/// Keep the first `max_lines` and mark how many were left out.
pub(crate) fn truncate_styled_lines(
	mut lines: Vec<Line<'static>>,
	max_lines: usize,
) -> Vec<Line<'static>> {
	if lines.len() > max_lines {
		let omitted = lines.len() - max_lines;
		lines.truncate(max_lines);
		lines.push(Line::from(Span::styled(
			format!("… +{omitted} lines (/v full shows all)"),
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

/// Render Markdown with the transcript's own style sheet. `width` is the budget table cells
/// wrap into; other blocks are wrapped later, as rows.
pub(crate) fn markdown_to_owned_lines(md: &str, width: u16) -> Vec<Line<'static>> {
	let options = tui_markdown::Options::new(MarkdownStyles).table_width(width);
	let flattened = flatten_breaks(md);
	let borrowed: Text<'_> = tui_markdown::from_str_with_options(&flattened, &options);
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

/// Replace `<br>` tags with one space. Models break lines inside table cells with them, a
/// Markdown table cannot hold a line break, and the tag printed literally is uglier than a
/// run-on sentence.
fn flatten_breaks(md: &str) -> String {
	let bytes = md.as_bytes();
	let mut out = String::with_capacity(md.len());
	let mut i = 0;
	while i < bytes.len() {
		let at_tag = bytes[i] == b'<'
			&& bytes[i + 1..]
				.get(..2)
				.is_some_and(|p| p.eq_ignore_ascii_case(b"br"));
		if at_tag {
			let mut j = i + 3;
			while bytes.get(j).is_some_and(u8::is_ascii_whitespace) {
				j += 1;
			}
			if bytes.get(j) == Some(&b'/') {
				j += 1;
			}
			if bytes.get(j) == Some(&b'>') {
				out.push(' ');
				i = j + 1;
				while bytes.get(i).is_some_and(u8::is_ascii_whitespace) {
					i += 1;
				}
				continue;
			}
		}
		let ch = md[i..].chars().next().unwrap_or_default();
		out.push(ch);
		i += ch.len_utf8();
	}
	out
}

pub(crate) fn render_plain_lines_to_rows(
	lines: &[Line<'static>],
	width: u16,
) -> Vec<Vec<Cell>> {
	wrap_lines_to_rows(lines, width.max(8))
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
	fn live_preview_leaves_tools_and_phases_to_the_status_line() {
		let mut turn = TurnUiState::new();
		assert!(build_live_preview_rows(&turn, 80, 10, 0).is_empty());
		turn.active_tools.push(ActiveTool {
			id: "call_123".to_string(),
			name: "patch_lines".to_string(),
			started_at: Instant::now(),
		});
		assert!(build_live_preview_rows(&turn, 80, 10, 0).is_empty());
	}

	#[test]
	fn live_preview_streams_text_and_keeps_its_tail_when_short_of_room() {
		let mut turn = TurnUiState::new();
		turn.live = LivePart::Text {
			markdown: "one\n\ntwo\n\nthree".to_string(),
		};
		let rows = build_live_preview_rows(&turn, 80, 10, 0);
		assert!(rows.len() >= 3);
		assert_eq!(build_live_preview_rows(&turn, 80, 2, 0).len(), 2);
	}

	#[test]
	fn table_cells_do_not_print_their_line_break_tags() {
		let md = "| a | b |\n| --- | --- |\n| tui | one.<br>two.<BR /> three |";
		let text: Vec<String> = markdown_to_owned_lines(md, 80)
			.iter()
			.map(Line::to_string)
			.collect();
		assert!(
			text.iter().any(|l| l.contains("one. two. three")),
			"{text:?}"
		);
		assert!(
			!text.iter().any(|l| l.to_lowercase().contains("<br")),
			"{text:?}"
		);
	}
}
