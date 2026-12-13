use super::*;

#[test]
fn interrupted_history_preserves_completed_tool_steps() {
	let mut history = Vec::new();
	let step = vec![Message::assistant("intermediate step")];
	record_interrupted_history(
		&mut history,
		Message::user("refactor foo"),
		step,
		"partial reply".to_string(),
	);
	assert_eq!(history.len(), 3);
}
