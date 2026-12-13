//! Pure geometry for one frame of the inline viewport: row budgets that saturate at tiny
//! sizes, shared by the driver and the frame renderer.

use ratatui::layout::Rect;

/// Input box rows the composer may grow to before it scrolls its own text.
const MAX_COMPOSER_ROWS: u16 = 6;
/// Transcript rows the live region may never take away.
const MIN_TAIL_ROWS: u16 = 3;
/// The shortest window the header is drawn in: it needs its own rows, the input box, a status
/// line, and a few transcript rows under it.
const HEADER_MIN_HEIGHT: u16 = 14;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct WorkbenchGeometry {
	pub(super) framed: bool,
	pub(super) comp_h: u16,
	pub(super) comp_scroll_y: u16,
	pub(super) live_h: u16,
	pub(super) tail_h: u16,
	/// Rows at the top of the window for the header's rule, and for the tabs standing on it when
	/// there are any; zero on a terminal too small.
	pub(super) header_h: u16,
	/// Rows under the live region for the deck, as many as it has lines; zero without room.
	pub(super) perch_h: u16,
}

/// Pure geometry for one frame, bottom-anchored: the status line takes the last row, the input
/// box sits above it, the deck is as tall as what it has to say, the live region grows upward
/// from there, the header takes the first rows, and the transcript tail gets whatever is left.
/// All arithmetic saturates at tiny sizes.
pub(super) fn workbench_geometry(
	area: Rect,
	raw_comp_lines: usize,
	cursor_y: u16,
	live_lines: usize,
	deck_lines: usize,
	tabs: bool,
) -> WorkbenchGeometry {
	let framed = area.height >= 6 && area.width >= 24;
	let borders = if framed { 2u16 } else { 0 };

	// The header is a rule, and a row taller when the tabs stand on it.
	let header_h = if framed && area.height >= HEADER_MIN_HEIGHT {
		if tabs { 2 } else { 1 }
	} else {
		0
	};

	// The deck is as tall as what it has to say, as long as a few transcript rows stay.
	let deck_room = area
		.height
		.saturating_sub(header_h + 1 + borders + 1 + MIN_TAIL_ROWS);
	let perch_h = if framed {
		(deck_lines as u16).min(deck_room)
	} else {
		0
	};

	let max_comp_h = area
		.height
		.saturating_sub(1 + borders + header_h + MIN_TAIL_ROWS + perch_h)
		.clamp(1, MAX_COMPOSER_ROWS);
	let comp_h = u16::try_from(raw_comp_lines)
		.unwrap_or(u16::MAX)
		.clamp(1, max_comp_h);
	let comp_scroll_y = cursor_y.saturating_sub(comp_h.saturating_sub(1));

	let above = area
		.height
		.saturating_sub(1 + borders + comp_h + perch_h + header_h);
	let live_h = u16::try_from(live_lines)
		.unwrap_or(u16::MAX)
		.min(above.saturating_sub(MIN_TAIL_ROWS));

	WorkbenchGeometry {
		framed,
		comp_h,
		comp_scroll_y,
		live_h,
		tail_h: above - live_h,
		header_h,
		perch_h,
	}
}
