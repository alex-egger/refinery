use super::*;
use refinery_tools::permissions::PermissionClass;

fn read_request(summary: &str) -> ApprovalRequest {
	ApprovalRequest {
		id: 1,
		session_id: 1,

		since: std::time::Instant::now(),
		subject: ApprovalSubject::Tool {
			name: "read_file".into(),
			class: PermissionClass::Read,
			summary: summary.into(),
		},
	}
}

fn plain(lines: &[Line<'static>]) -> Vec<String> {
	lines
		.iter()
		.map(|line| {
			line.spans
				.iter()
				.map(|span| span.content.to_string())
				.collect()
		})
		.collect()
}

#[test]
fn a_tool_prompt_says_what_the_call_is_about_and_how_to_answer() {
	let lines = build_approval_lines(&read_request("file src/main.rs · end_line 120"), 80);
	assert_eq!(
		plain(&lines),
		vec![
			"read_file wants to read:",
			"  file src/main.rs · end_line 120",
			"  y once · a always for read_file · n or esc refuse",
		]
	);
	assert_eq!(
		plain(&build_approval_lines(&read_request(""), 80))[1],
		"  (no arguments)"
	);
}

#[test]
fn a_long_summary_wraps_at_spaces_and_says_when_more_was_left() {
	assert_eq!(wrap_rows("one two three", 20, 3), vec!["one two three"]);
	assert_eq!(
		wrap_rows("one two three four five six", 9, 3),
		vec!["one two", "three", "four fiv…"]
	);
	// A word longer than a row is cut into pieces that fit.
	let long = "x".repeat(25);
	assert_eq!(
		wrap_rows(&long, 10, 3),
		vec!["x".repeat(10), "x".repeat(10), "x".repeat(5)]
	);
	assert_eq!(wrap_rows("  ", 10, 3), Vec::<String>::new());
}
