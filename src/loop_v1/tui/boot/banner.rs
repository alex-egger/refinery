//! Permanent scrollback welcome banner and box-drawing card frame helpers.

use std::time::Duration;

use ratatui::{
	style::{Color, Modifier, Style},
	text::{Line, Span},
};

use crate::loop_v1::tui::{
	state::format_duration,
	theme::{
		ACCENT_ERR, ACCENT_OK, ACCENT_WARN, BADGE_FG_DARK, BORDER_DIM, BRAND_CYAN,
		BRAND_INDIGO, BRAND_VIOLET, TEXT_BODY, TEXT_BRIGHT, TEXT_DIM, TEXT_MUTED,
		shimmer_spans,
	},
};

use super::VERSION;

/// Build the permanent Welcome Card committed into scrollback once boot completes.
#[allow(clippy::too_many_arguments)]
pub(crate) fn build_welcome_banner_lines(
	width: u16,
	workspace: &str,
	model: &str,
	native_tool_count: usize,
	total_tool_count: usize,
	mcp_connected: &[(String, usize)],
	warnings: &[String],
	boot_elapsed: Duration,
) -> Vec<Line<'static>> {
	let box_w = (width as usize).clamp(40, 86);
	let inner_w = box_w.saturating_sub(4);
	let mcp_tool_count = total_tool_count.saturating_sub(native_tool_count);

	let mut lines = Vec::new();
	lines.push(build_top_border(
		box_w,
		&format!("∞ loop-engineering v{VERSION}"),
		&format!("ready in {}", format_duration(boot_elapsed)),
		BORDER_DIM,
		0,
	));

	lines.push(frame_row(
		vec![
			Span::styled(
				" LOOP ",
				Style::default()
					.fg(BADGE_FG_DARK)
					.bg(BRAND_CYAN)
					.add_modifier(Modifier::BOLD),
			),
			Span::styled("  workspace ", Style::default().fg(TEXT_DIM)),
			Span::styled(
				workspace.to_string(),
				Style::default()
					.fg(TEXT_BRIGHT)
					.add_modifier(Modifier::BOLD),
			),
			Span::styled("  ·  model ", Style::default().fg(TEXT_DIM)),
			Span::styled(
				model.to_string(),
				Style::default().fg(BRAND_CYAN).add_modifier(Modifier::BOLD),
			),
		],
		inner_w,
		BORDER_DIM,
	));

	lines.push(frame_row(
		vec![
			Span::styled(" tools     ", Style::default().fg(TEXT_DIM)),
			Span::styled(
				format!("{native_tool_count} native"),
				Style::default().fg(ACCENT_OK).add_modifier(Modifier::BOLD),
			),
			Span::styled(
				" (read · outline · grep · patch · cargo)",
				Style::default().fg(TEXT_MUTED),
			),
			Span::styled(" + ", Style::default().fg(TEXT_DIM)),
			Span::styled(
				format!("{mcp_tool_count} mcp"),
				Style::default()
					.fg(BRAND_INDIGO)
					.add_modifier(Modifier::BOLD),
			),
		],
		inner_w,
		BORDER_DIM,
	));

	let mut mcp_spans = vec![Span::styled(" servers   ", Style::default().fg(TEXT_DIM))];
	if mcp_connected.is_empty() {
		mcp_spans.push(Span::styled(
			"none connected",
			Style::default().fg(TEXT_MUTED),
		));
	} else {
		for (idx, (name, count)) in mcp_connected.iter().enumerate() {
			if idx > 0 {
				mcp_spans.push(Span::styled("  ·  ", Style::default().fg(TEXT_DIM)));
			}
			mcp_spans.push(Span::styled("● ", Style::default().fg(ACCENT_OK)));
			mcp_spans.push(Span::styled(
				name.clone(),
				Style::default().fg(TEXT_BODY).add_modifier(Modifier::BOLD),
			));
			mcp_spans.push(Span::styled(
				format!(" ({count})"),
				Style::default().fg(TEXT_MUTED),
			));
		}
	}
	lines.push(frame_row(mcp_spans, inner_w, BORDER_DIM));

	lines.push(frame_row(
		vec![
			Span::styled(" controls  ", Style::default().fg(TEXT_DIM)),
			Span::styled("Esc", Style::default().fg(ACCENT_WARN)),
			Span::styled(" vim · ", Style::default().fg(TEXT_MUTED)),
			Span::styled("Enter", Style::default().fg(BRAND_CYAN)),
			Span::styled(" send · ", Style::default().fg(TEXT_MUTED)),
			Span::styled("Alt+Enter", Style::default().fg(BRAND_CYAN)),
			Span::styled(" nl · ", Style::default().fg(TEXT_MUTED)),
			Span::styled(":cmd", Style::default().fg(BRAND_VIOLET)),
			Span::styled(" · ", Style::default().fg(TEXT_MUTED)),
			Span::styled("/model", Style::default().fg(BRAND_CYAN)),
			Span::styled(" · ", Style::default().fg(TEXT_MUTED)),
			Span::styled("/help", Style::default().fg(BRAND_CYAN)),
		],
		inner_w,
		BORDER_DIM,
	));

	lines.push(build_bottom_border(box_w, BORDER_DIM));

	for warn in warnings {
		lines.push(Line::from(vec![
			Span::styled(
				" ⚠ warn ",
				Style::default()
					.fg(ACCENT_WARN)
					.add_modifier(Modifier::BOLD),
			),
			Span::styled(warn.clone(), Style::default().fg(TEXT_MUTED)),
		]));
	}

	lines.push(Line::default());
	lines
}

pub(super) fn status_item_spans(
	icon: &str,
	icon_color: Color,
	label: &str,
	detail: &str,
	timing: Option<String>,
) -> Vec<Span<'static>> {
	let mut spans = vec![
		Span::raw(" "),
		Span::styled(
			format!("{icon} "),
			Style::default().fg(icon_color).add_modifier(Modifier::BOLD),
		),
		Span::styled(format!("{label:<14} "), Style::default().fg(TEXT_BRIGHT)),
		Span::styled(detail.to_string(), Style::default().fg(TEXT_MUTED)),
	];
	if let Some(t) = timing {
		spans.push(Span::styled(
			format!(" · {t}"),
			Style::default().fg(TEXT_DIM),
		));
	}
	spans
}

pub(super) fn build_top_border(
	box_w: usize,
	left_title: &str,
	right_meta: &str,
	border_color: Color,
	tick: usize,
) -> Line<'static> {
	let border_style = Style::default().fg(border_color);
	let left_label = format!(" {left_title} ");
	let right_label = format!(" {right_meta} ");
	let left_w = left_label.chars().count();
	let right_w = right_label.chars().count();

	let chrome_w = 4 + left_w + right_w;
	if box_w <= chrome_w {
		let fill = "─".repeat(box_w.saturating_sub(2));
		return Line::from(Span::styled(format!("╭{fill}╮"), border_style));
	}

	let fill_w = box_w - chrome_w;
	let mut spans = vec![Span::styled("╭─", border_style)];
	if tick > 0 {
		spans.extend(shimmer_spans(&left_label, tick, 0.035, 0.03, true));
	} else {
		spans.push(Span::styled(
			left_label,
			Style::default().fg(BRAND_CYAN).add_modifier(Modifier::BOLD),
		));
	}
	spans.push(Span::styled("─".repeat(fill_w), border_style));
	spans.push(Span::styled(right_label, Style::default().fg(TEXT_DIM)));
	spans.push(Span::styled("─╮", border_style));
	Line::from(spans)
}

pub(super) fn build_divider(box_w: usize, border_color: Color) -> Line<'static> {
	let fill = "─".repeat(box_w.saturating_sub(2));
	Line::from(Span::styled(
		format!("├{fill}┤"),
		Style::default().fg(border_color),
	))
}

pub(super) fn build_bottom_border(box_w: usize, border_color: Color) -> Line<'static> {
	let fill = "─".repeat(box_w.saturating_sub(2));
	Line::from(Span::styled(
		format!("╰{fill}╯"),
		Style::default().fg(border_color),
	))
}

/// Wrap `spans` inside `│ ... │` padded or clipped to exact `inner_w` display columns.
pub(super) fn frame_row(
	spans: Vec<Span<'static>>,
	inner_w: usize,
	border_color: Color,
) -> Line<'static> {
	let border_style = Style::default().fg(border_color);
	let mut clipped: Vec<Span<'static>> = Vec::with_capacity(spans.len() + 3);
	clipped.push(Span::styled("│ ", border_style));

	let mut used = 0usize;
	for span in spans {
		if used >= inner_w {
			break;
		}
		let w = span.width();
		if used + w <= inner_w {
			used += w;
			clipped.push(span);
		} else {
			let remain = inner_w - used;
			let mut acc = String::new();
			let mut acc_w = 0usize;
			for ch in span.content.chars() {
				let cw = Span::raw(ch.to_string()).width();
				if acc_w + cw > remain {
					break;
				}
				acc.push(ch);
				acc_w += cw;
			}
			used += acc_w;
			if !acc.is_empty() {
				clipped.push(Span::styled(acc, span.style));
			}
			break;
		}
	}

	if used < inner_w {
		clipped.push(Span::raw(" ".repeat(inner_w - used)));
	}
	clipped.push(Span::styled(" │", border_style));
	let _ = ACCENT_ERR;
	Line::from(clipped)
}
