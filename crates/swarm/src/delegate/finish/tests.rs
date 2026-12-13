use super::*;

#[test]
fn the_completion_card_shows_the_report_without_the_protocol_marker() {
	assert_eq!(
		completion_summary(
			"[[FINAL]]: the table is ruled: every move has its word and its \
			 reason"
		),
		"the table is ruled: every move has its word and its reason"
	);
	// Prose the run said before the marker on the same line goes too: the marker is where
	// the report starts.
	assert_eq!(
		completion_summary(
			"move filed. [[FINAL]]:analysis written: what broke, and what \
			 to watch"
		),
		"analysis written: what broke, and what to watch"
	);
	// The card shows the first line: a marker on a later line is not it, and the line
	// stands as it is.
	assert_eq!(
		completion_summary("move filed.\n[[FINAL]]:analysis written: what broke"),
		"move filed."
	);
	// A run that ended without the marker shows its first line as it is.
	assert_eq!(
		completion_summary("one paragraph, and no marker"),
		"one paragraph, and no marker"
	);
	let long = "x".repeat(120);
	assert_eq!(completion_summary(&long).chars().count(), 80);
	assert_eq!(completion_summary(""), "");
}

#[test]
fn the_marker_stays_on_the_raw_result_the_record_keeps() {
	// The hook reads the marker off the raw text, and the tests keep asserting on it: the
	// strip is on the card's summary alone.
	let raw = format!("{FINAL_MARKER} the table is ruled");
	assert!(raw.starts_with(FINAL_MARKER));
	assert_ne!(completion_summary(&raw), raw);
}
