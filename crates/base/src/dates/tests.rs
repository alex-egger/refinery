use super::*;

#[test]
fn an_iso_date_is_read_with_its_zone_and_without_one() {
	assert_eq!(iso("2026-12-01"), Some("2026-12-01T00:00:00Z".into()));
	assert_eq!(iso("2026-12-01T10:00"), Some("2026-12-01T10:00:00Z".into()));
	assert_eq!(
		iso("2026-12-01 10:00:00"),
		Some("2026-12-01T10:00:00Z".into())
	);
	assert_eq!(
		iso("2026-12-01T10:00:00.123Z"),
		Some("2026-12-01T10:00:00Z".into())
	);
	assert_eq!(
		iso("2026-12-01T10:00:00+02:00"),
		Some("2026-12-01T08:00:00Z".into())
	);
	// An offset east of the date line takes a day off.
	assert_eq!(
		iso("2026-12-01T01:30:00-0300"),
		Some("2026-12-01T04:30:00Z".into())
	);
	assert_eq!(iso("2026-13-01"), None);
	assert_eq!(iso("2026-12-01T25:00:00Z"), None);
	assert_eq!(iso("last Tuesday"), None);
}

#[test]
fn a_feeds_date_is_read_with_its_zone() {
	assert_eq!(
		rfc822("Mon, 01 Dec 2026 10:00:00 GMT"),
		Some("2026-12-01T10:00:00Z".into())
	);
	assert_eq!(
		rfc822("Tue, 02 Dec 2026 11:00:00 +0100"),
		Some("2026-12-02T10:00:00Z".into())
	);
	assert_eq!(
		rfc822("1 Dec 26 10:00 EST"),
		Some("2026-12-01T15:00:00Z".into())
	);
	assert_eq!(rfc822("Dec 2026"), None);
	assert_eq!(rfc822("Mon, 32 Dec 2026 10:00:00 GMT"), None);
	assert_eq!(rfc822("Mon, 29 Feb 2026 10:00:00 GMT"), None);
	assert_eq!(
		rfc822("Thu, 29 Feb 2024 10:00:00 GMT"),
		Some("2024-02-29T10:00:00Z".into())
	);
	assert_eq!(iso("2027-02-29"), None);
	assert_eq!(iso("2024-02-29"), Some("2024-02-29T00:00:00Z".into()));
	assert_eq!(compact("20261304"), None);
	assert_eq!(compact("20260230"), None);
	assert_eq!(any("20261204T120000Z"), Some("2026-12-04T12:00:00Z".into()));
	assert_eq!(compact("20261204"), Some("2026-12-04T00:00:00Z".into()));
	assert_eq!(compact("20261304"), None);
	assert_eq!(compact("2026120"), None);
}

#[test]
fn the_calendar_agrees_with_the_clock() {
	// 1970-01-01, a leap day, and the day after a year that is not a leap year.
	assert_eq!(days_from_civil(1970, 1, 1), 0);
	assert_eq!(days_from_civil(2024, 2, 29), 19_782);
	assert_eq!(civil_from_days(19_782), (2024, 2, 29));
	assert_eq!(civil_from_days(days_from_civil(2026, 12, 5)), (2026, 12, 5));
	assert_eq!(stamp(1_766_678_400), "2025-12-25T16:00:00Z");
}
