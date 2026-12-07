//! The tab picker overlay: which row is selected, what the host knows about each tab beyond the
//! strip's flags, and the exact-width lines that show both.

use ratatui::{
	style::{Modifier, Style},
	text::{Line, Span},
};

use crate::loop_v1::tui::theme::{
	ACCENT_WARN, BRAND_CYAN, TEXT_DIM, TEXT_MUTED, format_tokens,
};

use super::lines::{exact_width, truncate};
use super::{TITLE_MAX_CHARS, Workbench};

/// Rows the tab picker shows at once. The live region keeps the last rows of an overlay, so the
/// window follows the selection rather than letting the selected tab fall off the top.
const PICKER_ROWS: usize = 8;

/// Tab picker overlay state: which row is selected. It opens on the tab that is waiting for the
/// user, or on the one on screen when nothing waits.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PickerState {
	pub open: bool,
	pub selection: usize,
}

/// What the host knows about a tab beyond the strip's flags: the conversation it holds and what
/// it has spent. The workbench keeps no session state of its own, so the host hands these over
/// as they change and the picker shows them.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct TabFacts {
	pub messages: usize,
	pub tokens: u64,
	pub cost: f64,
}

/// The first row of a window of [`PICKER_ROWS`] rows that holds `selection`.
fn picker_window_first(selection: usize, len: usize) -> usize {
	if len <= PICKER_ROWS {
		0
	} else {
		selection
			.saturating_sub(PICKER_ROWS / 2)
			.min(len - PICKER_ROWS)
	}
}

/// Exact-width tab picker: one row per tab with its place in the strip, what it is doing, and
/// what it holds and has spent. A call waiting for the user is named first, because that row is
/// the one worth reaching. Plain rows on the terminal's own background; the selection is marked
/// with the accent and the tab on screen with a `*`.
pub fn build_picker_lines(wb: &Workbench, width: u16) -> Vec<Line<'static>> {
	let w = width as usize;
	if w == 0 {
		return Vec::new();
	}
	let dim = Style::default().fg(TEXT_DIM);
	let muted = Style::default().fg(TEXT_MUTED);
	let accent = Style::default().fg(BRAND_CYAN).add_modifier(Modifier::BOLD);
	let waiting_style = Style::default()
		.fg(ACCENT_WARN)
		.add_modifier(Modifier::BOLD);
	let len = wb.tabs().len();
	let selection = wb.picker.selection.min(len.saturating_sub(1));
	let first = picker_window_first(selection, len);
	let last = (first + PICKER_ROWS).min(len);
	let mut lines = Vec::with_capacity(last - first + 2);
	lines.push(exact_width(
		vec![
			Span::styled(" tabs ", accent),
			Span::styled(
				if len > PICKER_ROWS {
					format!("{}–{} of {len}", first + 1, last)
				} else {
					format!("{len} open")
				},
				dim,
			),
		],
		w,
	));
	for (idx, tab) in wb.tabs().iter().enumerate().skip(first).take(last - first) {
		let selected = idx == selection;
		let on_screen = idx == wb.active_index();
		let (mark, label_style) = if selected {
			("●", accent)
		} else {
			(" ", muted)
		};
		let facts = wb.facts(tab.id);
		let mut state: Vec<String> = Vec::new();
		if tab.running {
			state.push("running".to_string());
		}
		if tab.queued > 0 {
			state.push(format!("{} queued", tab.queued));
		}
		if tab.has_draft {
			state.push("draft".to_string());
		}
		if tab.unread > 0 {
			state.push(format!("+{}", tab.unread));
		}
		let mut spans = vec![
			Span::styled(
				format!(
					"  {mark} {}{:>2} ",
					if on_screen { "*" } else { " " },
					idx + 1
				),
				label_style,
			),
			Span::styled(
				format!(
					"{:<TITLE_MAX_CHARS$}",
					truncate(&tab.title, TITLE_MAX_CHARS)
				),
				label_style,
			),
			Span::styled(" ", dim),
		];
		if wb.is_waiting(tab.id) {
			spans.push(Span::styled("waiting for you", waiting_style));
			if !state.is_empty() {
				spans.push(Span::styled(" · ", dim));
			}
		}
		if !state.is_empty() {
			spans.push(Span::styled(state.join(" · "), muted));
		}
		spans.push(Span::styled(
			format!(
				" · {} msgs · {} tok · ${:.5}",
				facts.messages,
				format_tokens(facts.tokens),
				facts.cost
			),
			dim,
		));
		lines.push(exact_width(spans, w));
	}
	lines.push(exact_width(
		vec![Span::styled(" ↑/↓ select · enter switch · esc close", dim)],
		w,
	));
	lines
}
