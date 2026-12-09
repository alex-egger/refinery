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
