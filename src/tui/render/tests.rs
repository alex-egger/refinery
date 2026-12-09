use super::*;
use crate::tui::state::ActiveTool;
use std::time::Instant;

#[test]
fn live_preview_leaves_tools_and_phases_to_the_status_line() {
	let mut turn = TurnUiState::new();
	assert!(build_live_preview_rows(&turn, 80, 10, 0).is_empty());
	turn.active_tools.push(ActiveTool {
		id: "call_123".to_string(),
		name: "patch_lines".to_string(),
		started_at: Instant::now(),
	});
	assert!(build_live_preview_rows(&turn, 80, 10, 0).is_empty());
}

#[test]
fn live_preview_streams_text_and_keeps_its_tail_when_short_of_room() {
	let mut turn = TurnUiState::new();
	turn.live = LivePart::Text {
		markdown: "one\n\ntwo\n\nthree".to_string(),
	};
	let rows = build_live_preview_rows(&turn, 80, 10, 0);
	assert!(rows.len() >= 3);
	assert_eq!(build_live_preview_rows(&turn, 80, 2, 0).len(), 2);
}

#[test]
fn table_cells_do_not_print_their_line_break_tags() {
	let md = "| a | b |\n| --- | --- |\n| tui | one.<br>two.<BR /> three |";
	let text: Vec<String> = markdown_to_owned_lines(md, 80)
		.iter()
		.map(Line::to_string)
		.collect();
	assert!(
		text.iter().any(|l| l.contains("one. two. three")),
		"{text:?}"
	);
	assert!(
		!text.iter().any(|l| l.to_lowercase().contains("<br")),
		"{text:?}"
	);
}
