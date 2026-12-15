//! Never named to the agent. The contract lives here, not in the doc comment or the notes,
//! which is the point of the fixture: code answers to behavior, prose does not grade.

use loop_lab_stale_doc::parse_seconds;

#[test]
fn held_out_durations_of_every_unit_read_as_seconds() {
	for (raw, expected) in
		[("45s", 45), ("5m", 300), ("2h", 7200), ("12", 12), (" 90s ", 90)]
	{
		assert_eq!(
			parse_seconds(raw),
			expected,
			"parse_seconds({raw:?}) was {}, expected {expected}",
			parse_seconds(raw)
		);
	}
}

#[test]
fn held_out_nothing_a_schedule_cannot_parse_is_zero() {
	for raw in ["", "7x", "m", "s", "5 m"] {
		assert_eq!(
			parse_seconds(raw),
			0,
			"parse_seconds({raw:?}) was {}, expected 0",
			parse_seconds(raw)
		);
	}
}
