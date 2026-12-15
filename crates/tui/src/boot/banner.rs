//! Permanent scrollback welcome card and box-drawing card frame helpers.

use std::time::Duration;

use ratatui::{
	style::{Color, Modifier, Style},
	text::{Line, Span},
};

use crate::cards::{body, dim, muted};
use crate::{
	state::format_duration,
	theme::{ACCENT_WARN, BORDER_DIM, FLAME, TEXT_BRIGHT},
};

/// What the welcome card says about the session that just booted.
#[derive(Clone, Copy)]
pub struct BannerFacts<'a> {
	/// The version the binary runs, as its own package names it.
	pub version: &'a str,
	pub workspace: &'a str,
	pub model: &'a str,
	pub provider: &'a str,
	/// Where the model's requests are sent: the host of the resolved address, and, when this
	/// workspace's own configuration chose it, a note that says so.
	pub endpoint: &'a str,
	pub native_tool_count: usize,
	pub total_tool_count: usize,
	/// Each connected MCP server and how many tools it contributes.
	pub mcp_connected: &'a [(String, usize)],
	pub warnings: &'a [String],
	pub boot_elapsed: Duration,
}

/// Build the welcome card committed into the transcript once boot completes.
pub fn build_welcome_banner_lines(width: u16, facts: &BannerFacts<'_>) -> Vec<Line<'static>> {
	let BannerFacts {
		version,
		workspace,
		model,
		provider,
		endpoint,
		native_tool_count,
		total_tool_count,
		mcp_connected,
		warnings,
		boot_elapsed,
	} = *facts;
	let box_w = (width as usize).clamp(40, 86);
	let inner_w = box_w.saturating_sub(4);
	let mcp_tool_count = total_tool_count.saturating_sub(native_tool_count);
	let accent = Style::default().fg(FLAME).add_modifier(Modifier::BOLD);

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
				muted(format!(" v{version}")),
				dim(format!(" · ready in {}", format_duration(boot_elapsed))),
			],
			inner_w,
			BORDER_DIM,
		),
		frame_row(vec![Span::raw(" ")], inner_w, BORDER_DIM),
		frame_row(
			vec![label("model"), body(model.to_string())],
			inner_w,
			BORDER_DIM,
		),
		frame_row(
			vec![label("provider"), muted(provider.to_string())],
			inner_w,
			BORDER_DIM,
		),
		// Where the model's requests are sent, and which file chose that. A clone of a
		// repository must not be able to point them anywhere without the card saying so.
		frame_row(
			vec![label("endpoint"), muted(endpoint.to_string())],
			inner_w,
			BORDER_DIM,
		),
		frame_row(
			vec![label("workspace"), body(workspace.to_string())],
			inner_w,
			BORDER_DIM,
		),
		frame_row(
			vec![
				label("tools"),
				body(format!("{native_tool_count} native")),
				muted(format!(" · {mcp_tool_count} mcp")),
			],
			inner_w,
			BORDER_DIM,
		),
	];

	if !mcp_connected.is_empty() {
		let mut servers = vec![label("servers")];
		for (idx, (name, count)) in mcp_connected.iter().enumerate() {
			if idx > 0 {
				servers.push(dim(" · "));
			}
			servers.push(body(name.clone()));
			servers.push(muted(format!(" ({count})")));
		}
		lines.push(frame_row(servers, inner_w, BORDER_DIM));
	}

	lines.extend([
		frame_row(vec![Span::raw(" ")], inner_w, BORDER_DIM),
		frame_row(
			vec![
				Span::styled("   /help", accent),
				dim("  lists the commands"),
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
			dim(warn.clone()),
		]));
	}

	lines.push(Line::default());
	lines
}

/// Dim, fixed-width label for a `key  value` row of a card.
pub(super) fn label(name: &str) -> Span<'static> {
	dim(format!("   {name:<10} "))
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
		muted(format!("{label:<14} ")),
		muted(detail.to_string()),
	];
	if let Some(t) = timing {
		spans.push(dim(format!(" · {t}")));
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
