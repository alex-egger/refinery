//! The small text shapes the game's tables, prompts and logs share.
//!
//! A table row keeps the first line of a piece of a move and cuts it where the column ends; a
//! prompt and a log both name the sides the same way. Each of those lived in three places with
//! three widths, so they live here once.

/// The first non-empty line of `text`, trimmed and cut at `max` characters, with an ellipsis
/// where it was cut. Empty text, or text with no line in it, gives an empty string.
pub(crate) fn first_line_cut(text: &str, max: usize) -> String {
	let line = text
		.lines()
		.map(str::trim)
		.find(|line| !line.is_empty())
		.unwrap_or("");
	let mut cut: String = line.chars().take(max).collect();
	if line.chars().count() > max {
		cut.push('…');
	}
	cut
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_line_is_cut_where_the_column_ends_and_says_so() {
		assert_eq!(first_line_cut("short", 80), "short");
		let long = "a".repeat(81);
		let cut = first_line_cut(&long, 80);
		assert_eq!(cut.chars().count(), 81, "the cut keeps 80 and the ellipsis");
		assert!(cut.ends_with('…'), "{cut}");
	}

	#[test]
	fn the_first_line_that_has_something_in_it_is_the_one_kept() {
		assert_eq!(
			first_line_cut("\n\n  the second line  \nlater", 80),
			"the second line"
		);
		assert_eq!(first_line_cut("", 80), "");
		assert_eq!(first_line_cut("\n \n", 80), "");
	}
}
