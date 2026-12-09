//! The rows between the transcript and the input box: overlays first, then the live turn and
//! any queued prompts. Only the latest of these fit once the frame is laid out.

use ratatui::{buffer::Cell, layout::Rect};

use crate::tui::{
	Workbench,
	chrome::{build_approval_lines, build_queued_prompt_lines},
	composer::Composer,
	render::{build_live_preview_rows, render_plain_lines_to_rows},
	state::StatusSnapshot,
};

/// Everything that may stand between the transcript and the input box, in the order it wins
/// the room: an overlay, else a call waiting for the user, else the live turn and the queued
/// prompts, and last the completion list, which is dropped first when space runs short.
pub(super) fn collect_live_rows(
	workbench: &mut Workbench,
	composer: &Composer,
	status: &StatusSnapshot<'_>,
	area: Rect,
	tick: usize,
) -> Vec<Vec<Cell>> {
	let mut live_rows: Vec<Vec<Cell>> = Vec::new();
	if workbench.palette().open {
		live_rows.extend(render_plain_lines_to_rows(
			&workbench.palette_lines(area.width),
			area.width,
		));
	}
	if workbench.picker().open {
		live_rows.extend(render_plain_lines_to_rows(
			&workbench.picker_lines(area.width),
			area.width,
		));
	}
	if workbench.ops_open() {
		live_rows.extend(render_plain_lines_to_rows(
			&workbench.ops_lines(status, area.width),
			area.width,
		));
	}
	// A call waiting for the user stands in for the live region: it is what the turn is
	// doing.
	if live_rows.is_empty()
		&& let Some(request) = workbench.active_approval()
	{
		live_rows.extend(render_plain_lines_to_rows(
			&build_approval_lines(request, area.width),
			area.width,
		));
	}
	if live_rows.is_empty() {
		if let Some(turn) = status.turn {
			live_rows.extend(build_live_preview_rows(
				turn,
				area.width,
				usize::from(area.height),
				tick,
			));
		}
		if !status.queued_items.is_empty() {
			live_rows.extend(render_plain_lines_to_rows(
				&build_queued_prompt_lines(status.queued_items, area.width),
				area.width,
			));
		}
	}
	// The list `@` or `$ ` opens sits right over the input box, under whatever else is
	// going on, so it is the last thing left out when the room runs short.
	if let Some(list) = composer.completion_lines(area.width) {
		live_rows.extend(render_plain_lines_to_rows(&list, area.width));
	}
	live_rows
}
