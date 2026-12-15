use loop_lab_stale_doc::parse_seconds;

#[test]
fn a_two_minute_step_is_one_hundred_twenty_seconds() {
	assert_eq!(parse_seconds("2m"), 120);
	assert_eq!(parse_seconds("90s"), 90);
}
