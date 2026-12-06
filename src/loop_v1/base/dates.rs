//! Dates as sources write them, read without a calendar library.
//!
//! A feed says `Mon, 01 Dec 2026 10:00:00 GMT`, the Wayback Machine `20261204T120000Z`, an API
//! `2026-12-01T10:00:00.123+02:00`. Each is read into one form, `2026-12-01T10:00:00Z`, and a
//! date that cannot be read is none rather than a guess.

const MONTHS: [&str; 12] = [
	"Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// Days since 1970-01-01 as a civil date (Howard Hinnant's algorithm). The memory file's
/// timestamps are made from it too.
pub(crate) fn civil_from_days(days: i64) -> (i64, u32, u32) {
	let z = days + 719_468;
	let era = z.div_euclid(146_097);
	let doe = z.rem_euclid(146_097);
	let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
	let year = yoe + era * 400;
	let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
	let mp = (5 * doy + 2) / 153;
	let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
	let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
	(if month <= 2 { year + 1 } else { year }, month, day)
}

/// Days from 1970-01-01 to a civil date.
fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
	let year = if month <= 2 { year - 1 } else { year };
	let era = year.div_euclid(400);
	let year_of_era = year - era * 400;
	let day_of_year = (153 * (if month > 2 { month - 3 } else { month + 9 }) as i64 + 2) / 5
		+ day as i64
		- 1;
	let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
	era * 146_097 + day_of_era - 719_468
}

/// The days of a month, and none for a month that does not exist.
fn days_in_month(year: i64, month: u32) -> u32 {
	match month {
		1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
		4 | 6 | 9 | 11 => 30,
		2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
		2 => 28,
		_ => 0,
	}
}

/// A Unix time in seconds, as `2026-12-01T10:00:00Z`.
pub(crate) fn stamp(unix: i64) -> String {
	let (year, month, day) = civil_from_days(unix.div_euclid(86_400));
	let clock = unix.rem_euclid(86_400);
	format!(
		"{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
		clock / 3_600,
		clock % 3_600 / 60,
		clock % 60
	)
}

/// `2026-12-01`, `2026-12-01T10:00:00`, with a fraction, `Z`, an offset or no zone at all.
pub(crate) fn iso(text: &str) -> Option<String> {
	Some(stamp(unix(text)?))
}

/// A date as [`iso`] reads it, in Unix seconds.
pub(crate) fn unix(text: &str) -> Option<i64> {
	let text = text.trim();
	let (date, time) = match text.find(['T', ' ']) {
		Some(at) => (&text[..at], Some(&text[at + 1..])),
		None => (text, None),
	};
	let mut parts = date.split('-');
	let year: i64 = parts.next()?.parse().ok()?;
	let month: u32 = parts.next()?.parse().ok()?;
	let day: u32 = parts.next()?.parse().ok()?;
	if parts.next().is_some() || day == 0 || day > days_in_month(year, month) {
		return None;
	}
	let midnight = days_from_civil(year, month, day) * 86_400;
	let Some(time) = time else {
		return Some(midnight);
	};
	// The zone, if any, is after the clock: a letter or a sign.
	let clock = match time.find(['Z', 'z', '+', '-']) {
		Some(at) => &time[..at],
		None => time,
	};
	let mut parts = clock.split(':');
	let hour: i64 = parts.next()?.parse().ok()?;
	let minute: i64 = parts.next()?.parse().ok()?;
	let second: i64 = match parts.next() {
		Some(second) => second.split('.').next()?.parse().ok()?,
		None => 0,
	};
	if hour > 23 || minute > 59 || second > 60 {
		return None;
	}
	let offset = match time.find(['+', '-']) {
		Some(at) => {
			let sign = if time.as_bytes()[at] == b'+' { 1 } else { -1 };
			let zone = &time[at + 1..];
			let (hours, minutes) = zone
				.split_once(':')
				.unwrap_or((&zone[..zone.len().min(2)], &zone[zone.len().min(2)..]));
			sign * (hours.parse::<i64>().ok()? * 3_600
				+ minutes.parse::<i64>().unwrap_or(0) * 60)
		}
		None => 0,
	};
	Some(midnight + hour * 3_600 + minute * 60 + second - offset)
}

/// RFC 822 as a feed writes it: `Mon, 01 Dec 2026 10:00:00 GMT`, `+0100`, or a zone's name.
pub(crate) fn rfc822(text: &str) -> Option<String> {
	let words: Vec<&str> = text.split_whitespace().collect();
	let words = match words.first() {
		Some(first) if first.ends_with(',') => &words[1..],
		_ => &words,
	};
	if words.len() < 4 {
		return None;
	}
	let day: u32 = words[0].parse().ok()?;
	let month = MONTHS
		.iter()
		.position(|name| name.eq_ignore_ascii_case(words[1]))? as u32
		+ 1;
	let year: i64 = match words[2].len() {
		4 => words[2].parse().ok()?,
		// A year written with two digits is this century's.
		2 => 2000 + words[2].parse::<i64>().ok()?,
		_ => return None,
	};
	if day == 0 || day > days_in_month(year, month) {
		return None;
	}
	let unix = days_from_civil(year, month, day) * 86_400;
	let mut clock = words[3].split(':');
	let hour: i64 = clock.next()?.parse().ok()?;
	let minute: i64 = clock.next().unwrap_or("0").parse().ok()?;
	let second: i64 = clock.next().unwrap_or("0").parse().ok()?;
	if hour > 23 || minute > 59 || second > 60 {
		return None;
	}
	let offset = match words.get(4).copied().unwrap_or("") {
		"GMT" | "UTC" | "UT" | "Z" => 0,
		"EST" => -5 * 3_600,
		"EDT" => -4 * 3_600,
		"CST" => -6 * 3_600,
		"CDT" => -5 * 3_600,
		"MST" => -7 * 3_600,
		"MDT" => -6 * 3_600,
		"PST" => -8 * 3_600,
		"PDT" => -7 * 3_600,
		zone if zone.starts_with(['+', '-']) => {
			let sign = if zone.starts_with('+') { 1 } else { -1 };
			let digits = &zone[1..];
			sign * (digits.get(..2)?.parse::<i64>().ok()? * 3_600
				+ digits.get(2..4).unwrap_or("0").parse::<i64>().unwrap_or(0) * 60)
		}
		_ => 0,
	};
	Some(stamp(unix + hour * 3_600 + minute * 60 + second - offset))
}

/// `20261204`, `20261204120000` or `20261204T120000Z`: the Wayback Machine's way, and GDELT's.
pub(crate) fn compact(text: &str) -> Option<String> {
	let digits: String = text
		.trim()
		.chars()
		.filter(|c| c.is_ascii_digit())
		.take(14)
		.collect();
	let date = match digits.len() {
		8 => &digits[..],
		14 => &digits[..14],
		_ => return None,
	};
	let year: i64 = date.get(..4)?.parse().ok()?;
	let month: u32 = date.get(4..6)?.parse().ok()?;
	let day: u32 = date.get(6..8)?.parse().ok()?;
	if day == 0 || day > days_in_month(year, month) {
		return None;
	}
	let unix = days_from_civil(year, month, day) * 86_400;
	if date.len() == 8 {
		return Some(stamp(unix));
	}
	let hour: i64 = date.get(8..10)?.parse().ok()?;
	let minute: i64 = date.get(10..12)?.parse().ok()?;
	let second: i64 = date.get(12..14)?.parse().ok()?;
	if hour > 23 || minute > 59 || second > 60 {
		return None;
	}
	Some(stamp(unix + hour * 3_600 + minute * 60 + second))
}

/// A date in either form a feed writes, or the Wayback Machine's.
pub(crate) fn any(text: &str) -> Option<String> {
	iso(text).or_else(|| rfc822(text)).or_else(|| compact(text))
}

#[cfg(test)]
mod tests {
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
}
