use super::*;

#[test]
fn a_started_run_says_its_leaves_and_where_the_report_lands() {
	let lines = started_lines("build or buy?");
	assert_eq!(lines.len(), 1);
	let said = lines[0].to_string();
	assert!(
		said.contains("decide-draft, decide-challenge and decide-score"),
		"{said}"
	);
	assert!(said.contains("decisions/"), "{said}");
	assert!(said.contains("\"build or buy?\" is running"), "{said}");
}

#[test]
fn a_run_without_the_memory_file_says_why_instead_of_failing_later() {
	let lines = off_lines(
		"`[memory] enabled = false` in the configuration: no note is \
		 saved, and this run is not recorded",
	);
	assert_eq!(lines.len(), 1);
	let said = lines[0].to_string();
	assert!(said.contains("[memory] enabled = false"), "{said}");
}
