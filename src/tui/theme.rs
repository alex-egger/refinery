//! Palette and typography for the terminal UI.
//!
//! A handful of hues, each with one job, over a steel neutral scale:
//!
//! - [`FLAME`] is the accent: the prompt marker, live activity, selection, inline code.
//! - [`TOOL_STEEL`] marks the agent's actions, the tool calls it makes.
//! - [`THINK_VIOLET`] is reasoning.
//! - [`ACCENT_OK`] is success, [`ACCENT_WARN`] is caution (and vim Normal mode), and
//!   [`ACCENT_ERR`] is failure.
//! - [`BRAND_VIOLET`] marks `:command` mode and nothing else.
//!
//! Nothing here sets a background, so the user's terminal theme shows through. Every colour is
//! tuned for a dark terminal: the brightest neutrals would vanish on a light one.

use ratatui::{
	style::{Color, Modifier, Style},
	text::Span,
};
use tui_markdown::{AlertKind, StyleSheet};

use crate::tools::permissions::PermissionClass;
use crate::tui::cards::border;

// ── Accent and semantic colours ──────────────────────────────────────────────

/// The accent: a refinery flame. Warm, so it stands apart from the steel it sits on.
pub(crate) const FLAME: Color = Color::Rgb(255, 158, 66); // #ff9e42
pub(crate) const ACCENT_OK: Color = Color::Rgb(74, 222, 128); // #4ade80
/// The agent's actions: the cool counterweight to the accent, so a tool call never reads as
/// live activity.
pub(crate) const TOOL_STEEL: Color = Color::Rgb(114, 198, 234); // #72c6ea
/// Caution. A lemon yellow, kept clear of the accent's orange.
pub(crate) const ACCENT_WARN: Color = Color::Rgb(247, 220, 104); // #f7dc68
pub(crate) const ACCENT_ERR: Color = Color::Rgb(255, 107, 107); // #ff6b6b
pub(crate) const BRAND_VIOLET: Color = Color::Rgb(196, 141, 255); // #c48dff
pub(crate) const THINK_VIOLET: Color = Color::Rgb(168, 150, 244); // #a896f4

// ── Neutral hierarchy ────────────────────────────────────────────────────────

pub(crate) const TEXT_BRIGHT: Color = Color::Rgb(244, 246, 249); // #f4f6f9
pub(crate) const TEXT_BODY: Color = Color::Rgb(217, 223, 231); // #d9dfe7
pub(crate) const TEXT_MUTED: Color = Color::Rgb(160, 174, 192); // #a0aec0
pub(crate) const TEXT_DIM: Color = Color::Rgb(124, 139, 158); // #7c8b9e
pub(crate) const BORDER_DIM: Color = Color::Rgb(62, 76, 94); // #3e4c5e
pub(crate) const DRAWER_BORDER: Color = Color::Rgb(92, 108, 129); // #5c6c81

// ── The factory's own colours ────────────────────────────────────────────────

/// Brick the light catches: the left edge of the works.
pub(crate) const BRICK_EDGE: Color = Color::Rgb(238, 142, 100); // #ee8e64
/// Brick.
pub(crate) const BRICK: Color = Color::Rgb(208, 100, 68); // #d06444
/// Brick in shade: the right edge, and the course the works stand on.
pub(crate) const BRICK_SHADE: Color = Color::Rgb(148, 64, 46); // #94402e
/// The sawtooth roof, and the rim of the stack.
pub(crate) const ROOF: Color = Color::Rgb(138, 156, 182); // #8a9cb6
pub(crate) const ROOF_SHADE: Color = Color::Rgb(93, 110, 135); // #5d6e87
/// The stack: pale, with a red band.
pub(crate) const STACK: Color = Color::Rgb(208, 216, 226); // #d0d8e2
pub(crate) const STACK_SHADE: Color = Color::Rgb(144, 156, 172); // #909cac
pub(crate) const STACK_BAND: Color = Color::Rgb(214, 74, 60); // #d64a3c
/// A lit window.
pub(crate) const WINDOW: Color = Color::Rgb(255, 214, 102); // #ffd666

const EIGHTH_BLOCKS: [char; 8] = [' ', '▏', '▎', '▍', '▌', '▋', '▊', '▉'];

/// The hue a class of tool asks in: the agent's own hue for reading, caution for changing files,
/// failure for anything that runs, and plain bright text for reaching the network.
pub(crate) fn class_color(class: PermissionClass) -> Color {
	match class {
		PermissionClass::Read => TOOL_STEEL,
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
		Style::new().fg(FLAME)
	}

	fn link(&self) -> Style {
		Style::new().fg(FLAME).add_modifier(Modifier::UNDERLINED)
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
	smooth_progress_bar_tinted(width, progress, FLAME)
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
			spans.push(border("─"));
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
mod tests;
