//! The top of the window: the refinery's mascot at the left, its rule running to the edge,
//! and the tabs standing on that rule with the active one lit.

use ratatui::{buffer::Cell, layout::Rect};

use super::render_cell_rows;
use crate::tui::{chrome::TabLine, mascot, render::render_plain_lines_to_rows};

/// Draw the header when the geometry gives it room. Nothing is drawn on a terminal too small
/// for any of it.
pub(super) fn render_header(
	frame: &mut ratatui::Frame,
	area: Rect,
	header_h: u16,
	sprite: &[Vec<Cell>],
	tabs: Option<&TabLine>,
) {
	if header_h == 0 {
		return;
	}
	render_cell_rows(
		frame,
		Rect::new(area.x, area.y, mascot::COLS, mascot::ROWS),
		sprite,
	);
	let rule = mascot::Mascot::rule(usize::from(area.width - mascot::COLS));
	render_cell_rows(
		frame,
		Rect::new(
			area.x + mascot::COLS,
			area.y + mascot::ROWS - 1,
			area.width - mascot::COLS,
			1,
		),
		&[rule],
	);
	if let Some(tabs) = tabs {
		let (x, w) = (area.x + mascot::COLS + 1, area.width - mascot::COLS - 1);
		let labels = render_plain_lines_to_rows(std::slice::from_ref(&tabs.labels), w)
			.into_iter()
			.next()
			.unwrap_or_default();
		render_cell_rows(
			frame,
			Rect::new(x, area.y + mascot::ROWS - 2, w, 1),
			&[labels],
		);
		render_cell_rows(
			frame,
			Rect::new(
				x + u16::try_from(tabs.lit_at).unwrap_or(u16::MAX),
				area.y + mascot::ROWS - 1,
				u16::try_from(tabs.lit.len()).unwrap_or(u16::MAX),
				1,
			),
			std::slice::from_ref(&tabs.lit),
		);
	}
}
