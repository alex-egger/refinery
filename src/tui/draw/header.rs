//! The top of the window: the rule the live window begins at, and the tabs standing on it
//! with the active one lit.

use ratatui::layout::Rect;

use super::render_cell_rows;
use crate::tui::{chrome::TabLine, mascot, render::render_plain_lines_to_rows};

/// Draw the header when the geometry gives it room: the rule across the window, and the tabs
/// standing on the row above it. Nothing is drawn on a terminal too small for any of it.
pub(super) fn render_header(
	frame: &mut ratatui::Frame,
	area: Rect,
	header_h: u16,
	tabs: Option<&TabLine>,
) {
	if header_h == 0 {
		return;
	}
	// The rule is the band's last row. The tabs stand on the row above it, which the geometry
	// only gives when there are tabs to put there.
	let rule_y = area.y + header_h - 1;
	render_cell_rows(
		frame,
		Rect::new(area.x, rule_y, area.width, 1),
		&[mascot::Mascot::rule(usize::from(area.width))],
	);
	let Some(tabs) = tabs.filter(|_| header_h > 1) else {
		return;
	};
	let labels = render_plain_lines_to_rows(std::slice::from_ref(&tabs.labels), area.width)
		.into_iter()
		.next()
		.unwrap_or_default();
	render_cell_rows(
		frame,
		Rect::new(area.x, rule_y - 1, area.width, 1),
		&[labels],
	);
	render_cell_rows(
		frame,
		Rect::new(
			area.x
				.saturating_add(u16::try_from(tabs.lit_at).unwrap_or(u16::MAX)),
			rule_y,
			u16::try_from(tabs.lit.len()).unwrap_or(u16::MAX),
			1,
		),
		std::slice::from_ref(&tabs.lit),
	);
}
