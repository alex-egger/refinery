//! Palette and typography for the terminal UI.
//!
//! A handful of hues, each with one job, over a slate neutral scale:
//!
//! - [`BRAND_CYAN`] is the accent: the prompt marker, live activity, selection.
//! - [`TOOL_GOLD`] marks the agent's actions, the tool calls it makes.
//! - [`THINK_VIOLET`] is reasoning.
//! - [`ACCENT_OK`] is success, [`ACCENT_WARN`] is caution (and vim Normal mode), and
//!   [`ACCENT_ERR`] is failure.
//! - [`BRAND_VIOLET`] marks `:command` mode and nothing else.
//!
//! Nothing here sets a background, so the user's terminal theme shows through.

use ratatui::{
	style::{Color, Modifier, Style},
	text::Span,
};
use tui_markdown::{AlertKind, StyleSheet};

use crate::loop_v1::tools::permissions::PermissionClass;

// ── Accent and semantic colours ──────────────────────────────────────────────

pub(crate) const BRAND_CYAN: Color = Color::Rgb(56, 189, 248); // #38bdf8
pub(crate) const ACCENT_OK: Color = Color::Rgb(52, 211, 153); // #34d399
pub(crate) const TOOL_GOLD: Color = Color::Rgb(251, 191, 36); // #fbbf24
pub(crate) const ACCENT_WARN: Color = Color::Rgb(251, 146, 60); // #fb923c
pub(crate) const ACCENT_ERR: Color = Color::Rgb(248, 113, 113); // #f87171
pub(crate) const BRAND_VIOLET: Color = Color::Rgb(192, 132, 252); // #c084fc
pub(crate) const THINK_VIOLET: Color = Color::Rgb(167, 139, 250); // #a78bfa

// ── Neutral hierarchy ────────────────────────────────────────────────────────

pub(crate) const TEXT_BRIGHT: Color = Color::Rgb(248, 250, 252); // #f8fafc
pub(crate) const TEXT_BODY: Color = Color::Rgb(226, 232, 240); // #e2e8f0
pub(crate) const TEXT_MUTED: Color = Color::Rgb(165, 180, 200); // #a5b4c8
pub(crate) const TEXT_DIM: Color = Color::Rgb(122, 140, 162); // #7a8ca2
pub(crate) const BORDER_DIM: Color = Color::Rgb(58, 74, 98); // #3a4a62
pub(crate) const DRAWER_BORDER: Color = Color::Rgb(84, 100, 122); // #54647a

const EIGHTH_BLOCKS: [char; 8] = [' ', '▏', '▎', '▍', '▌', '▋', '▊', '▉'];

/// The hue a class of tool asks in: the accent for reading, caution for changing files, failure
/// for anything that runs, and plain bright text for reaching the network.
pub(crate) fn class_color(class: PermissionClass) -> Color {
	match class {
		PermissionClass::Read => BRAND_CYAN,
		PermissionClass::Write => ACCENT_WARN,
		PermissionClass::Run => ACCENT_ERR,
		PermissionClass::Network => TEXT_BRIGHT,
	}
}

/// Markdown typography for assistant text: bold headings with no background and no `#` markers,
/// accent inline code, muted list markers and blockquotes, and alerts labelled by word.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct MarkdownStyles;

impl StyleSheet for MarkdownStyles {
	fn heading(&self, level: u8) -> Style {
		if level <= 2 {
			Style::new().add_modifier(Modifier::BOLD)
		} else {
			Style::new().fg(TEXT_MUTED).add_modifier(Modifier::BOLD)
		}
	}

	fn code(&self) -> Style {
		Style::new().fg(BRAND_CYAN)
	}

	fn link(&self) -> Style {
		Style::new()
			.fg(BRAND_CYAN)
			.add_modifier(Modifier::UNDERLINED)
	}

	fn blockquote(&self) -> Style {
		Style::new().fg(TEXT_MUTED)
	}

	fn metadata_block(&self) -> Style {
		Style::new().fg(TEXT_MUTED)
	}

	fn math_inline(&self) -> Style {
		Style::new().fg(TEXT_MUTED).add_modifier(Modifier::ITALIC)
	}

	fn math_display(&self) -> Style {
		Style::new().fg(TEXT_MUTED)
	}

	fn heading_marker(&self, _level: u8) -> &str {
		""
	}

	fn alert(&self, kind: AlertKind) -> Style {
		match kind {
			AlertKind::Note | AlertKind::Tip | AlertKind::Important => {
				Style::new().fg(TEXT_MUTED)
			}
			AlertKind::Warning => Style::new().fg(ACCENT_WARN),
			AlertKind::Caution => Style::new().fg(ACCENT_ERR),
		}
	}

	fn alert_icon(&self, _kind: AlertKind) -> &str {
		""
	}

	fn table_header(&self) -> Style {
		Style::new().add_modifier(Modifier::BOLD)
	}

	fn table_border(&self) -> Style {
		Style::new().fg(TEXT_DIM)
	}

	fn list_marker(&self) -> Style {
		Style::new().fg(TEXT_MUTED)
	}
}

/// Render a solid 1/8th-cell progress bar of exact terminal column `width`.
pub(crate) fn smooth_progress_bar(width: usize, progress: f32) -> Vec<Span<'static>> {
	smooth_progress_bar_tinted(width, progress, BRAND_CYAN)
}

/// [`smooth_progress_bar`] with the fill in `color`.
pub(crate) fn smooth_progress_bar_tinted(
	width: usize,
	progress: f32,
	color: Color,
) -> Vec<Span<'static>> {
	if width == 0 {
		return Vec::new();
	}
	let clamped = progress.clamp(0.0, 1.0);
	let total_eighths = ((width as f32) * 8.0 * clamped).round() as usize;
	let full_cells = (total_eighths / 8).min(width);
	let rem_eighths = total_eighths % 8;

	let mut spans = Vec::with_capacity(width);
	for i in 0..width {
		if i < full_cells {
			spans.push(Span::styled("█", Style::default().fg(color)));
		} else if i == full_cells && rem_eighths > 0 {
			spans.push(Span::styled(
				EIGHTH_BLOCKS[rem_eighths].to_string(),
				Style::default().fg(color),
			));
		} else {
			spans.push(Span::styled("─", Style::default().fg(BORDER_DIM)));
		}
	}

	spans
}

/// Format token counts compactly with thousands separators or `k`/`M` suffixes.
pub(crate) fn format_tokens(n: u64) -> String {
	if n >= 1_000_000 {
		format!("{:.2}M", (n as f64) / 1_000_000.0)
	} else if n >= 100_000 {
		format!("{:.1}k", (n as f64) / 1_000.0)
	} else if n >= 1_000 {
		format!("{},{:03}", n / 1_000, n % 1_000)
	} else {
		n.to_string()
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use ratatui::text::Line;

	#[test]
	fn progress_bar_preserves_exact_column_width_across_ratios() {
		for ratio in [0.0, 0.13, 0.5, 0.87, 1.0] {
			let line = Line::from(smooth_progress_bar(24, ratio));
			assert_eq!(line.width(), 24, "unexpected width at ratio {ratio}");
		}
	}

	#[test]
	fn format_tokens_formats_small_medium_and_large_counts() {
		assert_eq!(format_tokens(0), "0");
		assert_eq!(format_tokens(942), "942");
		assert_eq!(format_tokens(12_405), "12,405");
		assert_eq!(format_tokens(245_600), "245.6k");
		assert_eq!(format_tokens(1_500_000), "1.50M");
	}
}
