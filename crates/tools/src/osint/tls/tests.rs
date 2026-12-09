use super::*;

#[test]
fn unix_time_becomes_a_date() {
	assert_eq!(date(0), "1970-01-01");
	assert_eq!(date(1_767_225_599), "2025-12-31");
	assert_eq!(date(1_767_225_600), "2026-01-01");
}
