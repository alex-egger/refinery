use super::*;

#[test]
fn a_card_dims_its_head_and_colours_its_silent_sources() {
	let lines = card_lines(
		"watch: 2 watch(es) due · asked 2026-12-06T02:03:00Z\ncoastguard · feed · 2 new of \
			 2 in the feed · asked 2026-12-06T02:03:00Z\nslow stayed silent: a.test answered \
			 429",
	);
	assert_eq!(lines.len(), 3);
	assert_eq!(lines[0].spans[0].style.fg, Some(TEXT_MUTED));
	assert_eq!(lines[1].spans[0].style.fg, Some(TEXT_BODY));
	assert_eq!(lines[2].spans[0].style.fg, Some(ACCENT_WARN));
	assert!(lines[2].spans[0].content.contains("slow stayed silent"));
}
