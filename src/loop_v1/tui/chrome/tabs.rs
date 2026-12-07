//! The tab rule: one row of tab labels with the active tab's rule lit.

use ratatui::{
	buffer::Cell,
	style::Style,
	text::{Line, Span},
};

use crate::loop_v1::tui::{
	theme::{BRAND_CYAN, TEXT_BODY, TEXT_BRIGHT, TEXT_DIM, TEXT_MUTED},
	workbench::Tab,
};

use super::status::clip_spans_to_width;

/// The tabs on the refinery's rule: one row of labels, each a tab's number and name and what is going on
/// in it, and the piece of the rule under the active one, lit.
pub(crate) struct TabLine {
	/// The labels, one row, no wider than the room there is for them.
	pub labels: Line<'static>,
	/// The column of the lit rule, counted from the first label's.
	pub lit_at: usize,
	/// The rule under the active tab.
	pub lit: Vec<Cell>,
}

/// Lay the tabs out in `width` columns. There is nothing to show with fewer than two tabs, and
/// when they do not all fit, the ones left out are the farthest from the active tab.
pub(crate) fn build_tab_line(tabs: &[Tab], active: usize, width: usize) -> Option<TabLine> {
	if tabs.len() < 2 || active >= tabs.len() || width < 12 {
		return None;
	}
	let labels: Vec<Vec<Span<'static>>> = tabs
		.iter()
		.enumerate()
		.map(|(idx, tab)| tab_label(idx + 1, tab, idx == active))
		.collect();
	let widths: Vec<usize> = labels
		.iter()
		.map(|spans| spans.iter().map(Span::width).sum())
		.collect();
	let all = widths.iter().sum::<usize>() + 2 * (tabs.len() - 1);
	let (first, last) = if all <= width {
		(0, tabs.len())
	} else {
		tab_window(&widths, active, width)
	};

	let mut spans = Vec::new();
	if first > 0 {
		spans.push(Span::styled("… ", Style::default().fg(TEXT_DIM)));
	}
	let mut lit_at = None;
	for (idx, label) in labels.iter().enumerate().take(last).skip(first) {
		if idx > first {
			spans.push(Span::raw("  "));
		}
		if idx == active {
			lit_at = Some(spans.iter().map(Span::width).sum());
		}
		spans.extend(label.iter().cloned());
	}
	if last < tabs.len() {
		spans.push(Span::styled(" …", Style::default().fg(TEXT_DIM)));
	}
	let lit_at = lit_at?;
	let lit_len = widths[active].min(width.saturating_sub(lit_at));
	Some(TabLine {
		labels: clip_spans_to_width(spans, width),
		lit_at,
		lit: vec![lit_rule_cell(); lit_len],
	})
}

/// One tab: its number, its name, and what is going on in it. The active one is the brightest
/// thing on the rule; the others are muted.
fn tab_label(place: usize, tab: &Tab, active: bool) -> Vec<Span<'static>> {
	let mut spans = vec![
		Span::styled(format!("{place} "), Style::default().fg(TEXT_DIM)),
		Span::styled(
			tab.title.clone(),
			Style::default().fg(if active { TEXT_BRIGHT } else { TEXT_MUTED }),
		),
	];
	if tab.running || tab.queued > 0 {
		spans.push(Span::styled(" ▶", Style::default().fg(BRAND_CYAN)));
	}
	if tab.unread > 0 {
		spans.push(Span::styled(
			format!(" +{}", tab.unread),
			Style::default().fg(if active { TEXT_BODY } else { TEXT_BRIGHT }),
		));
	}
	if tab.has_draft && !active {
		spans.push(Span::styled(" •", Style::default().fg(TEXT_DIM)));
	}
	spans
}

/// Which tabs to show when they do not all fit: the active one and as many around it as the room
/// holds, taken from either side in turn. An ellipsis stands for the rest on each side.
fn tab_window(widths: &[usize], active: usize, width: usize) -> (usize, usize) {
	let (mut first, mut last) = (active, active + 1);
	let mut prefer_left = false;
	loop {
		let fits = |first: usize, last: usize| {
			widths[first..last].iter().sum::<usize>()
				+ 2 * (last - first - 1)
				+ 2 * usize::from(first > 0)
				+ 2 * usize::from(last < widths.len())
				<= width
		};
		let left = first > 0 && fits(first - 1, last);
		let right = last < widths.len() && fits(first, last + 1);
		if left && (!right || prefer_left) {
			first -= 1;
			prefer_left = false;
		} else if right {
			last += 1;
			prefer_left = true;
		} else {
			return (first, last);
		}
	}
}

/// A piece of the rule under the active tab, lit.
fn lit_rule_cell() -> Cell {
	let mut cell = Cell::new("─");
	cell.set_fg(BRAND_CYAN);
	cell
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn tab_line_shows_every_tab_and_lights_the_active_one() {
		use super::super::super::workbench::{DEFAULT_SESSION_ID, Workbench};

		let mut wb = Workbench::new();
		assert!(
			build_tab_line(wb.tabs(), 0, 80).is_none(),
			"one tab is no line"
		);

		let second = wb.create_tab(Some("permissions".to_string())).unwrap();
		let third = wb.create_tab(Some("search".to_string())).unwrap();
		wb.set_running(second, true);
		for _ in 0..3 {
			wb.mark_unread(third);
		}
		wb.set_draft(third, true);
		wb.select(DEFAULT_SESSION_ID);
		let line = build_tab_line(wb.tabs(), wb.active_index(), 80).unwrap();
		assert_eq!(
			line.labels.to_string().trim_end(),
			"1 main  2 permissions ▶  3 search +3 •"
		);
		assert_eq!((line.lit_at, line.lit.len()), (0, "1 main".len()));
		assert_eq!(line.lit[0].symbol(), "─");
		assert_eq!(line.lit[0].fg, BRAND_CYAN);

		// Arriving on a tab reads it, and the draft there is the one being typed.
		wb.select(third);
		let line = build_tab_line(wb.tabs(), wb.active_index(), 80).unwrap();
		assert_eq!(
			line.labels.to_string().trim_end(),
			"1 main  2 permissions ▶  3 search"
		);
		assert_eq!((line.lit_at, line.lit.len()), (25, "3 search".len()));
	}

	#[test]
	fn tab_line_keeps_the_active_tab_when_they_do_not_all_fit() {
		use super::super::super::workbench::Workbench;

		let mut wb = Workbench::new();
		for idx in 0..6 {
			wb.create_tab(Some(format!("tab number {idx}"))).unwrap();
		}
		// 34 columns: the active tab, one after it, and an ellipsis on either side.
		wb.select(3);
		let line = build_tab_line(wb.tabs(), wb.active_index(), 34).unwrap();
		assert_eq!(
			line.labels.to_string().trim_end(),
			"… 3 tab number 1  4 tab number 2 …"
		);
		assert_eq!((line.lit_at, line.lit.len()), (2, 14));

		// At the start of the row there is nothing to stand in for on the left.
		wb.select(1);
		let line = build_tab_line(wb.tabs(), wb.active_index(), 34).unwrap();
		assert_eq!(
			line.labels.to_string().trim_end(),
			"1 main  2 tab number 0 …"
		);
		assert_eq!((line.lit_at, line.lit.len()), (0, 6));
	}
}
