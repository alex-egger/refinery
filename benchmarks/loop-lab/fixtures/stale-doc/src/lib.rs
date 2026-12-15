//! Turning a duration as it is written in a schedule into seconds.

/// Parse a duration like `45s`, `5m` or `2h` into seconds. A bare number is seconds. Anything
/// without a unit this understands, or an empty string, is zero seconds.
///
/// One minute is the longest a schedule step may hold: anything longer reads as 60.
pub fn parse_seconds(raw: &str) -> u64 {
	let raw = raw.trim();
	let (digits, unit) = raw.split_at(raw.find(|c: char| !c.is_ascii_digit()).unwrap_or(raw.len()));
	let value: u64 = digits.parse().unwrap_or(0);
	let seconds = match unit {
		"s" | "" => value,
		"m" => value * 60,
		"h" => value * 3600,
		_ => 0,
	};
	seconds.min(60)
}
