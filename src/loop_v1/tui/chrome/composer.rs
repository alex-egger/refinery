//! Input box borders, framed composer lines, and queued-prompt rows.

use ratatui::{
	style::{Color, Style},
	text::{Line, Span},
};

use crate::loop_v1::tui::{
	composer::VimMode,
	render::sanitize_text,
	theme::{BORDER_DIM, BRAND_VIOLET, TEXT_DIM, TEXT_MUTED},
};

/// Border colour for the input box: violet while a `:command` is being typed, dim otherwise.
/// The prompt marker alone carries the vim mode.
pub(crate) fn composer_border_color(mode: VimMode) -> Color {
	match mode {
		VimMode::Command => BRAND_VIOLET,
		_ => BORDER_DIM,
	}
}

/// Top rounded border of the input box.
pub(crate) fn build_composer_top_border(width: u16, border_col: Color) -> Line<'static> {
	let fill = "─".repeat(width.saturating_sub(2) as usize);
	Line::from(Span::styled(
		format!("╭{fill}╮"),
		Style::default().fg(border_col),
	))
}

/// Bottom rounded border of the input box.
pub(crate) fn build_composer_bottom_border(width: u16, border_col: Color) -> Line<'static> {
	let fill = "─".repeat(width.saturating_sub(2) as usize);
	Line::from(Span::styled(
		format!("╰{fill}╯"),
		Style::default().fg(border_col),
	))
}

/// Frame a single visual line of the input box inside `│ ... │` padded to exact `width`.
pub(crate) fn frame_composer_line(
	mut inner_spans: Vec<Span<'static>>,
	width: u16,
	border_col: Color,
) -> Line<'static> {
	let inner_w = width.saturating_sub(4) as usize;
	let border_style = Style::default().fg(border_col);

	let used: usize = inner_spans.iter().map(Span::width).sum();
	let mut out = Vec::with_capacity(inner_spans.len() + 3);
	out.push(Span::styled("│ ", border_style));
	out.append(&mut inner_spans);
	if used < inner_w {
		out.push(Span::raw(" ".repeat(inner_w - used)));
	}
	out.push(Span::styled(" │", border_style));
	Line::from(out)
}

/// Queued prompts as plain dim rows above the input box, at most three of them.
pub(crate) fn build_queued_prompt_lines(queued: &[String], width: u16) -> Vec<Line<'static>> {
	let dim = Style::default().fg(TEXT_DIM);
	let max_preview = usize::from(width.saturating_sub(16)).max(12);
	let mut lines = Vec::new();
	for (idx, prompt) in queued.iter().take(3).enumerate() {
		let clean = sanitize_text(prompt.trim());
		let single_line = clean.lines().next().unwrap_or("");
		let mut chars = single_line.chars();
		let preview: String = chars.by_ref().take(max_preview).collect();
		let ellipsis = if chars.next().is_some() { "…" } else { "" };
		lines.push(Line::from(vec![
			Span::styled("  ↳ ", dim),
			Span::styled(format!("{} queued ", idx + 1), dim),
			Span::styled(
				format!("\"{preview}{ellipsis}\""),
				Style::default().fg(TEXT_MUTED),
			),
		]));
	}
	if queued.len() > 3 {
		lines.push(Line::from(Span::styled(
			format!("  ↳ +{} more queued", queued.len() - 3),
			dim,
		)));
	}
	lines
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn queued_prompt_rows_are_plain_and_capped() {
		let queued: Vec<String> = (0..5).map(|i| format!("prompt {i}")).collect();
		let lines = build_queued_prompt_lines(&queued, 80);

		assert_eq!(lines.len(), 4);
		assert!(lines[3].to_string().contains("+2 more queued"));
		assert!(!lines.iter().any(|l| l.to_string().contains('\n')));
	}
}
