use super::*;

/// What a source's rows become: the subagents still running or queued are counted in the head
/// and drawn one telemetry line and one prompt line each; a subagent that has ended is not live,
/// and with none live nothing is drawn at all.
#[test]
fn the_live_part_shows_the_subagents_that_are_running_or_queued_and_no_other() {
	let row = |id: usize, status: &str, model: &str| SubagentRow {
		id,
		role: "explorer".to_string(),
		model: model.to_string(),
		status: status.to_string(),
		prompt: "Find where the budget is checked.\nThe line after is not its first."
			.to_string(),
		turns_used: 3,
		elapsed_ms: 12_400,
		tokens_used: 51_200,
	};
	let given = vec![
		row(1, "running", "z-ai/glm-5.3"),
		row(2, "queued", "kimi"),
		row(3, "completed", "kimi"),
		row(4, "running", "openai/gpt-5"),
	];
	let styles = Styles::new();

	let (head, rows) = subagent_lines(&given, 100, &styles).expect("two run and one waits");
	let text = |line: &Line<'_>| line.to_string();
	assert_eq!(
		head.len(),
		1,
		"one head line: {:?}",
		head.iter().map(text).collect::<Vec<_>>()
	);
	assert!(
		text(&head[0]).ends_with("2 subagents running · 1 queued"),
		"{}",
		text(&head[0])
	);
	let drawn: Vec<String> = rows.iter().map(text).collect();
	assert_eq!(
		drawn.len(),
		6,
		"a telemetry line and a prompt line for each of the three: {drawn:?}"
	);
	assert!(
		drawn
			.iter()
			.all(|line| !line.contains("completed") && !line.contains("#3")),
		"an ended subagent is not drawn: {drawn:?}"
	);
	for (line, wanted) in [
		(
			0,
			vec!["#1", "explorer", "glm-5.3", "running", "turn 3", "tok"],
		),
		(2, vec!["#2", "kimi", "queued"]),
		(4, vec!["#4", "gpt-5", "running"]),
	] {
		for word in wanted {
			assert!(
				drawn[line].contains(word),
				"{} lacks {word}: {}",
				line,
				drawn[line]
			);
		}
	}
	assert_eq!(drawn[1], "     Find where the budget is checked.");
	assert_eq!(drawn[3], "     Find where the budget is checked.");
}

#[test]
fn with_no_subagent_running_or_queued_the_live_part_is_empty() {
	let styles = Styles::new();
	assert_eq!(subagent_lines(&[], 100, &styles), None);
	let ended = vec![SubagentRow {
		id: 9,
		role: "explorer".to_string(),
		model: "kimi".to_string(),
		status: "completed".to_string(),
		prompt: "done".to_string(),
		turns_used: 5,
		elapsed_ms: 1,
		tokens_used: 1,
	}];
	assert_eq!(subagent_lines(&ended, 100, &styles), None);
}
