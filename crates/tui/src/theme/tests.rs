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
