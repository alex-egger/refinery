//! The input box: its top and bottom borders, the sweep a just-landed turn leaves across the
//! top one, the composer's own lines, and the cursor where they end.

use ratatui::{layout::Rect, style::Color, text::Line, widgets::Paragraph};

use crate::tui::{
	SWEEP_CELLS,
	chrome::{build_composer_bottom_border, build_composer_top_border, frame_composer_line},
	layout::WorkbenchGeometry,
	theme::BRAND_CYAN,
};

/// What the input box shows this frame: the composer's lines as it laid them out, where its
/// cursor ends, the colour of the borders around them, and how far a just-landed turn's sweep
/// has travelled along the top one.
pub(super) struct ComposerBox {
	pub(super) lines: Vec<Line<'static>>,
	pub(super) cursor_x: u16,
	pub(super) cursor_y: u16,
	pub(super) border: Color,
	pub(super) sweep: Option<f32>,
}

/// Draw the input box at row `y`. A turn that just landed sweeps across its top border.
pub(super) fn render_composer_box(
	frame: &mut ratatui::Frame,
	area: Rect,
	y: u16,
	geo: &WorkbenchGeometry,
	input: ComposerBox,
) {
	let ComposerBox {
		lines,
		cursor_x,
		cursor_y,
		border,
		sweep,
	} = input;
	let mut y = y;
	if geo.framed {
		let top = build_composer_top_border(area.width, border);
		frame.render_widget(Paragraph::new(top), Rect::new(area.x, y, area.width, 1));
		if let Some(progress) = sweep {
			let travel = area.width.saturating_sub(2 + SWEEP_CELLS);
			let start = 1 + (progress * f32::from(travel)) as u16;
			for i in 0..SWEEP_CELLS {
				frame.buffer_mut()[(area.x + start + i, y)].set_fg(BRAND_CYAN);
			}
		}
		y += 1;
	}
	let comp_rect = Rect::new(area.x, y, area.width, geo.comp_h);
	let display_lines: Vec<Line<'static>> = lines
		.into_iter()
		.map(|line| {
			if geo.framed {
				frame_composer_line(line.spans, area.width, border)
			} else {
				line
			}
		})
		.collect();
	frame.render_widget(
		Paragraph::new(display_lines).scroll((geo.comp_scroll_y, 0)),
		comp_rect,
	);
	let visible_cur_y = cursor_y.saturating_sub(geo.comp_scroll_y);
	if visible_cur_y < comp_rect.height {
		let x_offset = if geo.framed { cursor_x + 2 } else { cursor_x };
		frame.set_cursor_position((
			(comp_rect.x + x_offset).min(comp_rect.right().saturating_sub(1)),
			comp_rect.y + visible_cur_y,
		));
	}
	y += geo.comp_h;
	if geo.framed {
		let bottom = build_composer_bottom_border(area.width, border);
		frame.render_widget(Paragraph::new(bottom), Rect::new(area.x, y, area.width, 1));
	}
}
