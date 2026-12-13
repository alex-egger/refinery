use super::*;

#[test]
fn median_and_p95_take_nearest_ranks() {
	let mut five = vec![
		Duration::from_millis(9),
		Duration::from_millis(1),
		Duration::from_millis(5),
		Duration::from_millis(3),
		Duration::from_millis(100),
	];
	let (median, p95) = median_and_p95(&mut five);
	assert_eq!(median, Duration::from_millis(5));
	assert_eq!(p95, Duration::from_millis(100));
}

#[test]
fn median_and_p95_track_twenty_ordered_samples() {
	let mut twenty: Vec<Duration> = (1..=20).map(Duration::from_millis).collect();
	let (median, p95) = median_and_p95(&mut twenty);
	assert_eq!(median, Duration::from_millis(11));
	assert_eq!(p95, Duration::from_millis(19));
}

/// The row is named for both parts, so it says both: a prompt's text alone was printed here
/// for a while, under this name.
#[test]
fn the_fixed_cost_is_printed_in_both_its_parts() {
	assert_eq!(
		fixed_line(3005, 35, 10030),
		"system prompt + tool schemas: 13035 tokens (fixed, not timed: the prompt 3005, 35 tools' schemas 10030)"
	);
}
