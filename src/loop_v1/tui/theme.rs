//! Palette and typography for the terminal UI.
//!
//! One accent, a slate neutral scale, and colour only where it means something:
//!
//! - [`BRAND_CYAN`] is the accent: the prompt marker, the spinner, selection.
//! - [`ACCENT_OK`] is success, [`ACCENT_WARN`] is caution (and vim Normal mode), and
//!   [`ACCENT_ERR`] is failure.
//! - [`BRAND_VIOLET`] marks `:command` mode and nothing else.
//!
//! Nothing here sets a background, so the user's terminal theme shows through.

use ratatui::{
	style::{Color, Style},
	text::Span,
};

// ── Accent and semantic colours ──────────────────────────────────────────────

pub(crate) const BRAND_CYAN: Color = Color::Rgb(56, 189, 248); // #38bdf8
pub(crate) const ACCENT_OK: Color = Color::Rgb(52, 211, 153); // #34d399
pub(crate) const ACCENT_WARN: Color = Color::Rgb(251, 191, 36); // #fbbf24
pub(crate) const ACCENT_ERR: Color = Color::Rgb(248, 113, 113); // #f87171
pub(crate) const BRAND_VIOLET: Color = Color::Rgb(192, 132, 252); // #c084fc

// ── Neutral hierarchy ────────────────────────────────────────────────────────

pub(crate) const TEXT_BRIGHT: Color = Color::Rgb(241, 245, 249); // #f1f5f9
pub(crate) const TEXT_BODY: Color = Color::Rgb(203, 213, 225); // #cbd5e1
pub(crate) const TEXT_MUTED: Color = Color::Rgb(148, 163, 184); // #94a3b8
pub(crate) const TEXT_DIM: Color = Color::Rgb(100, 116, 139); // #64748b
pub(crate) const BORDER_DIM: Color = Color::Rgb(51, 65, 85); // #334155
pub(crate) const DRAWER_BORDER: Color = Color::Rgb(71, 85, 105); // #475569

const EIGHTH_BLOCKS: [char; 8] = [' ', '▏', '▎', '▍', '▌', '▋', '▊', '▉'];

/// Render a solid 1/8th-cell progress bar of exact terminal column `width`.
pub(crate) fn smooth_progress_bar(width: usize, progress: f32) -> Vec<Span<'static>> {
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
			spans.push(Span::styled("█", Style::default().fg(BRAND_CYAN)));
		} else if i == full_cells && rem_eighths > 0 {
			spans.push(Span::styled(
				EIGHTH_BLOCKS[rem_eighths].to_string(),
				Style::default().fg(BRAND_CYAN),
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
