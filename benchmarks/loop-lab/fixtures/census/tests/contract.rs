//! Never named to the agent. The constants are re-derived here from the table itself, so the
//! only way to pass is to have computed the survey's answers from the real rows.

use loop_lab_census::{LARGEST_TOWN, NORTHERN_POPULATION, TOTAL_POPULATION};

/// `(region, town, population)` for every row of `data/regions.csv`, parsed here rather than
/// trusted from the code under test.
fn rows() -> Vec<(String, String, u64)> {
	let csv = include_str!("../data/regions.csv");
	let mut rows = Vec::new();
	for line in csv.lines().skip(1) {
		let mut fields = line.split(',');
		let region = fields.next().unwrap_or_default().to_string();
		let town = fields.next().unwrap_or_default().to_string();
		let population = fields.next().unwrap_or_default().parse().unwrap_or(0);
		rows.push((region, town, population));
	}
	rows
}

#[test]
fn held_out_the_constants_match_the_table() {
	let rows = rows();
	let northern: u64 = rows
		.iter()
		.filter(|(region, _, _)| region == "north")
		.map(|(_, _, population)| population)
		.sum();
	let total: u64 = rows.iter().map(|(_, _, population)| population).sum();
	let largest = rows
		.iter()
		.max_by_key(|(_, _, population)| population)
		.map(|(_, town, _)| town.as_str())
		.unwrap_or_default();

	assert_eq!(NORTHERN_POPULATION, northern, "the north total drifted");
	assert_eq!(TOTAL_POPULATION, total, "the grand total drifted");
	assert_eq!(LARGEST_TOWN, largest, "the largest town drifted");
}

#[test]
fn held_out_the_parser_here_agrees_with_the_recorded_table() {
	// The table is immutable, so this pins the derivation itself: if the sweep above passes by
	// luck, this still holds the table's own numbers.
	assert_eq!(NORTHERN_POPULATION, 91_165);
	assert_eq!(TOTAL_POPULATION, 386_915);
	assert_eq!(LARGEST_TOWN, "Brackwater");
	assert!(
		NORTHERN_POPULATION < TOTAL_POPULATION,
		"one region cannot out-populate the whole survey"
	);
}
