//! Live region rendering, Markdown conversion, and safe line wrapping.
//!
//! Submodules:
//! - [`tool_output`]: Structured JSON & plain-text tool result syntax highlighting (`LINE#HASH` anchors).
//! - [`live`]: the lines each kind of live part shows before it is committed.

mod live;
mod tool_output;

use live::live_lines;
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
	scrollback::{RULE, RULE_COLS},
	state::{LivePart, TurnUiState},
	theme::{BORDER_DIM, BRAND_CYAN, MarkdownStyles, THINK_VIOLET, TOOL_GOLD},
};
use crate::tui::cards::dim_italic;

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

	let Some((lead, detail)) = live_lines(turn, width) else {
		return Vec::new();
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
		lines.push(Line::from(dim_italic(format!(
			"… +{omitted} lines (/v full shows all)"
		))));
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
mod tests;
