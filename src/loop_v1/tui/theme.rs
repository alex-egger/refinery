//! Unified TrueColor palette, typography styles, and procedural animation helpers.
//!
//! Centralizes the cyber-slate visual identity shared across the animated boot screen,
//! permanent scrollback cards, live streaming previews, status bar, and prompt composer.

use ratatui::{
	style::{Color, Modifier, Style},
	text::Span,
};

// ── Brand & Accent Palette ───────────────────────────────────────────────────

pub(crate) const BRAND_CYAN_RGB: (u8, u8, u8) = (56, 189, 248); // #38bdf8
pub(crate) const BRAND_TEAL_RGB: (u8, u8, u8) = (45, 212, 191); // #2dd4bf
pub(crate) const BRAND_INDIGO_RGB: (u8, u8, u8) = (129, 140, 248); // #818cf8
pub(crate) const BRAND_VIOLET_RGB: (u8, u8, u8) = (192, 132, 252); // #c084fc
pub(crate) const ACCENT_OK_RGB: (u8, u8, u8) = (52, 211, 153); // #34d399

pub(crate) const BRAND_CYAN: Color = Color::Rgb(56, 189, 248);
pub(crate) const BRAND_TEAL: Color = Color::Rgb(45, 212, 191);
pub(crate) const BRAND_INDIGO: Color = Color::Rgb(129, 140, 248);
pub(crate) const BRAND_VIOLET: Color = Color::Rgb(192, 132, 252);

pub(crate) const ACCENT_OK: Color = Color::Rgb(52, 211, 153);
pub(crate) const ACCENT_WARN: Color = Color::Rgb(251, 191, 36);
pub(crate) const ACCENT_ERR: Color = Color::Rgb(251, 113, 133);

// ── Neutral Hierarchy ────────────────────────────────────────────────────────

pub(crate) const TEXT_BRIGHT: Color = Color::Rgb(241, 245, 249); // #f1f5f9
pub(crate) const TEXT_BODY: Color = Color::Rgb(203, 213, 225); // #cbd5e1
pub(crate) const TEXT_MUTED: Color = Color::Rgb(148, 163, 184); // #94a3b8
pub(crate) const TEXT_DIM: Color = Color::Rgb(100, 116, 139); // #64748b
pub(crate) const BORDER_DIM: Color = Color::Rgb(51, 65, 85); // #334155
pub(crate) const BADGE_FG_DARK: Color = Color::Rgb(15, 23, 42); // #0f172a
pub(crate) const SURFACE_BAR_BG: Color = Color::Rgb(15, 23, 42); // #0f172a
pub(crate) const SURFACE_PILL_BG: Color = Color::Rgb(30, 41, 59); // #1e293b
pub(crate) const ORCHESTRATOR_BADGE: Color = Color::Rgb(99, 102, 241); // #6366f1
pub(crate) const SUBAGENT_BADGE: Color = Color::Rgb(245, 158, 11); // #f59e0b
pub(crate) const DRAWER_BORDER: Color = Color::Rgb(71, 85, 105); // #475569

const EIGHTH_BLOCKS: [char; 8] = [' ', '▏', '▎', '▍', '▌', '▋', '▊', '▉'];

/// Linearly interpolate between two RGB triples (`t` clamped to `0.0..=1.0`).
#[inline]
pub(crate) fn lerp_rgb(a: (u8, u8, u8), b: (u8, u8, u8), t: f32) -> Color {
	let clamped = t.clamp(0.0, 1.0);
	let mix = |x: u8, y: u8| -> u8 {
		(f32::from(x) + (f32::from(y) - f32::from(x)) * clamped).round() as u8
	};
	Color::Rgb(mix(a.0, b.0), mix(a.1, b.1), mix(a.2, b.2))
}

/// Sample a seamless cyclic 4-stop brand gradient (`phase` wraps every `1.0`).
pub(crate) fn loop_wave_color(phase: f32) -> Color {
	let p = phase.rem_euclid(1.0) * 4.0;
	let seg = p.floor() as usize;
	let frac = p - p.floor();
	match seg {
		0 => lerp_rgb(BRAND_CYAN_RGB, BRAND_TEAL_RGB, frac),
		1 => lerp_rgb(BRAND_TEAL_RGB, BRAND_INDIGO_RGB, frac),
		2 => lerp_rgb(BRAND_INDIGO_RGB, BRAND_VIOLET_RGB, frac),
		_ => lerp_rgb(BRAND_VIOLET_RGB, BRAND_CYAN_RGB, frac),
	}
}

/// Render `text` with a traveling luminous brand wave across its characters.
pub(crate) fn shimmer_spans(
	text: &str,
	tick: usize,
	speed: f32,
	spread: f32,
	bold: bool,
) -> Vec<Span<'static>> {
	let base_phase = (tick as f32) * speed;
	text.chars()
		.enumerate()
		.map(|(idx, ch)| {
			let color = loop_wave_color((idx as f32) * spread - base_phase);
			let mut style = Style::default().fg(color);
			if bold {
				style = style.add_modifier(Modifier::BOLD);
			}
			Span::styled(ch.to_string(), style)
		})
		.collect()
}

/// Render a smooth 1/8th-cell fractional progress bar of exact terminal column `width`.
pub(crate) fn smooth_progress_bar(
	width: usize,
	progress: f32,
	tick: usize,
) -> Vec<Span<'static>> {
	if width == 0 {
		return Vec::new();
	}
	let clamped = progress.clamp(0.0, 1.0);
	let total_eighths = ((width as f32) * 8.0 * clamped).round() as usize;
	let full_cells = (total_eighths / 8).min(width);
	let rem_eighths = total_eighths % 8;

	let mut spans = Vec::with_capacity(width);
	let phase_shift = (tick as f32) * 0.045;

	for i in 0..width {
		let cell_pos = (i as f32) / (width.max(1) as f32);
		let active_color = if clamped >= 0.999 {
			lerp_rgb(BRAND_CYAN_RGB, ACCENT_OK_RGB, cell_pos)
		} else {
			loop_wave_color(cell_pos * 0.65 - phase_shift)
		};

		if i < full_cells {
			spans.push(Span::styled("█", Style::default().fg(active_color)));
		} else if i == full_cells && rem_eighths > 0 {
			spans.push(Span::styled(
				EIGHTH_BLOCKS[rem_eighths].to_string(),
				Style::default().fg(active_color),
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
			let line = Line::from(smooth_progress_bar(24, ratio, 7));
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

	#[test]
	fn shimmer_spans_match_input_character_count() {
		let spans = shimmer_spans("LOOP", 3, 0.05, 0.08, true);
		assert_eq!(spans.len(), 4);
	}
}
