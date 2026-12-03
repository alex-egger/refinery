//! Permanent scrollback welcome card and box-drawing card frame helpers.

use std::time::Duration;

use ratatui::{
	style::{Color, Modifier, Style},
	text::{Line, Span},
};

use crate::loop_v1::tui::{
	state::format_duration,
	theme::{
		ACCENT_WARN, BORDER_DIM, BRAND_CYAN, TEXT_BODY, TEXT_BRIGHT, TEXT_DIM, TEXT_MUTED,
	},
};

use super::VERSION;

/// Build the welcome card committed into the transcript once boot completes.
#[allow(clippy::too_many_arguments)]
pub(crate) fn build_welcome_banner_lines(
	width: u16,
	workspace: &str,
	model: &str,
	provider: &str,
	native_tool_count: usize,
	total_tool_count: usize,
	mcp_connected: &[(String, usize)],
	warnings: &[String],
	boot_elapsed: Duration,
) -> Vec<Line<'static>> {
	let box_w = (width as usize).clamp(40, 86);
	let inner_w = box_w.saturating_sub(4);
	let mcp_tool_count = total_tool_count.saturating_sub(native_tool_count);
	let accent = Style::default().fg(BRAND_CYAN).add_modifier(Modifier::BOLD);

	let mut lines = vec![
		build_top_border(box_w, BORDER_DIM),
		frame_row(
			vec![
				Span::styled("❯ ", accent),
				Span::styled(
					"refinery",
					Style::default()
						.fg(TEXT_BRIGHT)
						.add_modifier(Modifier::BOLD),
				),
				Span::styled(format!(" v{VERSION}"), Style::default().fg(TEXT_MUTED)),
				Span::styled(
					format!(" · ready in {}", format_duration(boot_elapsed)),
					Style::default().fg(TEXT_DIM),
				),
			],
			inner_w,
			BORDER_DIM,
		),
		frame_row(vec![Span::raw(" ")], inner_w, BORDER_DIM),
		frame_row(
			vec![
				label("model"),
				Span::styled(model.to_string(), Style::default().fg(TEXT_BODY)),
			],
			inner_w,
			BORDER_DIM,
		),
		frame_row(
			vec![
				label("provider"),
				Span::styled(provider.to_string(), Style::default().fg(TEXT_MUTED)),
			],
			inner_w,
			BORDER_DIM,
		),
		frame_row(
			vec![
				label("workspace"),
				Span::styled(workspace.to_string(), Style::default().fg(TEXT_BODY)),
			],
			inner_w,
			BORDER_DIM,
		),
		frame_row(
			vec![
				label("tools"),
				Span::styled(
					format!("{native_tool_count} native"),
					Style::default().fg(TEXT_BODY),
				),
				Span::styled(
					format!(" · {mcp_tool_count} mcp"),
					Style::default().fg(TEXT_MUTED),
				),
			],
			inner_w,
			BORDER_DIM,
		),
	];

	if !mcp_connected.is_empty() {
		let mut servers = vec![label("servers")];
		for (idx, (name, count)) in mcp_connected.iter().enumerate() {
			if idx > 0 {
				servers.push(Span::styled(" · ", Style::default().fg(TEXT_DIM)));
			}
			servers.push(Span::styled(name.clone(), Style::default().fg(TEXT_BODY)));
			servers.push(Span::styled(
				format!(" ({count})"),
				Style::default().fg(TEXT_MUTED),
			));
		}
		lines.push(frame_row(servers, inner_w, BORDER_DIM));
	}

	lines.extend([
		frame_row(vec![Span::raw(" ")], inner_w, BORDER_DIM),
		frame_row(
			vec![
				Span::styled("   /help", accent),
				Span::styled("  lists the commands", Style::default().fg(TEXT_DIM)),
			],
			inner_w,
			BORDER_DIM,
		),
		build_bottom_border(box_w, BORDER_DIM),
	]);

	for warn in warnings {
		lines.push(Line::from(vec![
			Span::styled(
				"▲ ",
				Style::default()
					.fg(ACCENT_WARN)
					.add_modifier(Modifier::BOLD),
			),
			Span::styled(warn.clone(), Style::default().fg(TEXT_DIM)),
		]));
	}

	lines.push(Line::default());
	lines
}

/// Dim, fixed-width label for a `key  value` row of a card.
pub(super) fn label(name: &str) -> Span<'static> {
	Span::styled(format!("   {name:<10} "), Style::default().fg(TEXT_DIM))
}

pub(super) fn status_item_spans(
	icon: &str,
	icon_color: Color,
	label: &str,
	detail: &str,
	timing: Option<String>,
) -> Vec<Span<'static>> {
	let mut spans = vec![
		Span::raw("   "),
		Span::styled(
			format!("{icon} "),
			Style::default().fg(icon_color).add_modifier(Modifier::BOLD),
		),
		Span::styled(format!("{label:<14} "), Style::default().fg(TEXT_MUTED)),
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

pub(super) fn build_top_border(box_w: usize, border_color: Color) -> Line<'static> {
	let fill = "─".repeat(box_w.saturating_sub(2));
	Line::from(Span::styled(
		format!("╭{fill}╮"),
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
	Line::from(clipped)
}
