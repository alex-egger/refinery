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

/// Every whole JSON object written in `text`, in the order they are written, as the text of
/// each. A run that wrote a tool call as text has it sitting in a sentence, a list or a code
/// fence, so the objects are found rather than the whole text parsed. An object that is never
/// closed is not returned: only a whole one counts, and nothing after an unclosed brace can
/// close either.
pub(crate) fn json_objects(text: &str) -> Vec<&str> {
	let bytes = text.as_bytes();
	let mut found = Vec::new();
	let mut index = 0;
	while let Some(offset) = bytes[index..].iter().position(|byte| *byte == b'{') {
		let start = index + offset;
		let Some(len) = object_len(&bytes[start..]) else {
			break;
		};
		found.push(&text[start..start + len]);
		index = start + len;
	}
	found
}

/// How many bytes the whole object that opens at the first byte of `text` takes, when `text`
/// opens one. A brace inside a string does not count, and an object left open at the end of
/// the text has no length. Whether the text between the braces is JSON at all is for the
/// caller to parse.
fn object_len(text: &[u8]) -> Option<usize> {
	let mut depth = 0usize;
	let mut in_string = false;
	let mut escaped = false;
	for (offset, byte) in text.iter().enumerate() {
		if in_string {
			if escaped {
				escaped = false;
			} else if *byte == b'\\' {
				escaped = true;
			} else if *byte == b'"' {
				in_string = false;
			}
			continue;
		}
		match byte {
			b'"' => in_string = true,
			b'{' | b'[' => depth += 1,
			b'}' | b']' => {
				depth = depth.saturating_sub(1);
				if depth == 0 {
					return Some(offset + 1);
				}
			}
			_ => {}
		}
	}
	None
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
	fn every_whole_object_in_the_text_is_found_wherever_it_sits() {
		let text = "Here is the call:\n```json\n{\"name\": \"make_move\", \"arguments\": {\"intent\": \"hold\"}}\n```\nand one more: {\"a\": 1}.";
		let objects = json_objects(text);
		assert_eq!(objects.len(), 2, "{objects:?}");
		assert!(objects[0].starts_with("{\"name\""), "{}", objects[0]);
		assert_eq!(objects[1], "{\"a\": 1}");
	}

	#[test]
	fn a_brace_inside_a_string_does_not_end_an_object_and_an_open_one_is_not_whole() {
		assert_eq!(
			json_objects("{\"intent\": \"close the } brace\", \"action\": \"a \\\" film\"}"),
			vec!["{\"intent\": \"close the } brace\", \"action\": \"a \\\" film\"}"]
		);
		// A call cut off mid-way is not an object, and nothing after it can close either.
		assert!(
			json_objects("{\"name\": \"make_move\", \"arguments\": {\"intent\": \"to")
				.is_empty()
		);
		assert!(json_objects("prose with no object at all").is_empty());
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
