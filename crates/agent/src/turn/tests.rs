use super::*;

/// The whole history, in its order: the line that was answered, the steps the turn completed
/// before it was cut off, and the reply with the mark on its last line. A count alone would let a
/// dropped step or a missing mark through.
fn interrupted_history(accumulated_text: &str) -> Vec<Message> {
	let mut history = Vec::new();
	record_interrupted_history(
		&mut history,
		Message::user("refactor foo"),
		vec![
			Message::assistant("first step"),
			Message::assistant("second step"),
		],
		accumulated_text.to_string(),
	);
	history
}

#[test]
fn interrupted_history_preserves_completed_tool_steps() {
	assert_eq!(
		interrupted_history("partial reply"),
		vec![
			Message::user("refactor foo"),
			Message::assistant("first step"),
			Message::assistant("second step"),
			Message::assistant("partial reply\n\n[turn interrupted]"),
		]
	);
}

#[test]
fn a_turn_cut_off_before_it_said_anything_is_marked_and_nothing_is_invented() {
	let history = interrupted_history("  \n");
	assert_eq!(history.len(), 4, "the two steps are kept: {history:?}");
	assert_eq!(history[3], Message::assistant("[turn interrupted]"));
}
