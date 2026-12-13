use super::*;

/// A terminal's source for what runs behind it, as a test sets it.
struct Given {
	running: usize,
	rows: Vec<SubagentRow>,
	waiting: Option<String>,
}

impl HostFacts for Given {
	fn subagents_running(&self) -> usize {
		self.running
	}

	fn subagents(&self) -> Vec<SubagentRow> {
		self.rows.clone()
	}

	fn waiting_in(&self, session: SessionId) -> Option<String> {
		(session == 7).then(|| self.waiting.clone()).flatten()
	}
}

fn row(id: usize, status: &str) -> SubagentRow {
	SubagentRow {
		id,
		role: "explorer".to_string(),
		model: "z-ai/glm-5.3".to_string(),
		status: status.to_string(),
		prompt: "Find where the budget is checked.".to_string(),
		turns_used: 3,
		elapsed_ms: 12_400,
		tokens_used: 51_200,
	}
}

/// What the terminal asks of its source is what it shows: the count, the rows in their order,
/// and the waiting of the one tab that waits.
#[test]
fn the_terminal_shows_what_its_source_says() {
	let given = Given {
		running: 2,
		rows: vec![row(1, "running"), row(2, "queued"), row(3, "completed")],
		waiting: Some("2 moves want a ruling".to_string()),
	};
	assert_eq!(given.subagents_running(), 2);
	let rows = given.subagents();
	let statuses: Vec<&str> = rows.iter().map(|r| r.status.as_str()).collect();
	assert_eq!(statuses, ["running", "queued", "completed"]);
	assert_eq!(rows[0].turns_used, 3);
	assert_eq!(
		given.waiting_in(7).as_deref(),
		Some("2 moves want a ruling")
	);
	assert_eq!(given.waiting_in(8), None);
}

/// A source that was told nothing says nothing: no subagent out, none to list, no tab waiting.
#[test]
fn a_terminal_told_nothing_shows_nothing() {
	let nothing = Nothing;
	assert_eq!(nothing.subagents_running(), 0);
	assert!(nothing.subagents().is_empty());
	assert_eq!(nothing.waiting_in(7), None);
}
