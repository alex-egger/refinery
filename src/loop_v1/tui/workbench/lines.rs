//! Pure text and span helpers: bounded titles, exact-width rows, and clipping.

use ratatui::text::{Line, Span};

use super::TITLE_MAX_CHARS;

/// A tab's name from the first prompt typed into it: its first line, whole words, no longer than
/// [`TITLE_MAX_CHARS`], with an ellipsis where it was cut. A `$` command names it by the command.
pub(super) fn title_from_prompt(prompt: &str) -> String {
	let Some(first) = prompt.lines().find(|line| !line.trim().is_empty()) else {
		return String::new();
	};
	let first = first.strip_prefix("$ ").unwrap_or(first);
	let words: Vec<&str> = first.split_whitespace().collect();
	let chars = |text: &str| text.chars().count();
	// A line that will be cut keeps a character of room for the ellipsis.
	let whole =
		words.iter().map(|word| chars(word)).sum::<usize>() + words.len().saturating_sub(1);
	let room = TITLE_MAX_CHARS - usize::from(whole > TITLE_MAX_CHARS);
	let mut out = String::new();
	for word in words.iter().copied() {
		if chars(&out) + chars(word) + usize::from(!out.is_empty()) > room {
			break;
		}
		if !out.is_empty() {
			out.push(' ');
		}
		out.push_str(word);
	}
	if whole > TITLE_MAX_CHARS {
		if out.is_empty() {
			// The first word is too long on its own: it is cut where the room ends.
			out = words[0].chars().take(room).collect();
		}
		out.push('…');
	}
	out
}

pub(super) fn prev_char_boundary(text: &str, cursor: usize) -> usize {
	let mut idx = cursor.saturating_sub(1).min(text.len());
	while idx > 0 && !text.is_char_boundary(idx) {
		idx -= 1;
	}
	idx
}

/// Tab titles are stored bounded so tab summaries remain predictable even for pathological input.
pub(super) fn bounded_title(title: &str) -> String {
	let trimmed = title.trim();
	let mut out = String::new();
	for (idx, ch) in trimmed.chars().enumerate() {
		if idx >= TITLE_MAX_CHARS {
			break;
		}
		out.push(ch);
	}
	out
}

/// Pad or clip `spans` to exactly `width` columns. Never sets a background.
pub(super) fn exact_width(spans: Vec<Span<'static>>, width: usize) -> Line<'static> {
	let mut used: usize = spans.iter().map(Span::width).sum();
	let mut out = spans;
	if used > width {
		out = clip_spans(out, width);
		used = out.iter().map(Span::width).sum();
	}
	if used < width {
		out.push(Span::raw(" ".repeat(width - used)));
	}
	Line::from(out)
}

pub(super) fn clip_spans(spans: Vec<Span<'static>>, width: usize) -> Vec<Span<'static>> {
	let mut out = Vec::new();
	let mut used = 0usize;
	for span in spans {
		if used >= width {
			break;
		}
		let w = span.width();
		if used + w <= width {
			used += w;
			out.push(span);
			continue;
		}
		let mut text = String::new();
		let mut tw = 0usize;
		for ch in span.content.chars() {
			let cw = Span::raw(ch.to_string()).width();
			if tw + cw > width - used {
				break;
			}
			text.push(ch);
			tw += cw;
		}
		if !text.is_empty() {
			out.push(Span::styled(text, span.style));
			used += tw;
		}
		break;
	}
	if used < width {
		out.push(Span::raw(" ".repeat(width - used)));
	}
	out
}

pub(super) fn truncate(text: &str, max: usize) -> String {
	if max == 0 {
		return String::new();
	}
	let mut used = 0usize;
	let mut out = String::new();
	for ch in text.chars() {
		let w = Span::raw(ch.to_string()).width();
		if used + w > max {
			break;
		}
		out.push(ch);
		used += w;
	}
	out
}

#[cfg(test)]
mod tests {
	use super::super::Workbench;
	use super::*;

	#[test]
	fn a_tab_is_named_after_its_first_prompt_unless_it_was_named() {
		assert_eq!(
			title_from_prompt("  Walk the permissions\nand the rest  "),
			"Walk the permissions"
		);
		assert_eq!(
			title_from_prompt("fix the failing test in the composer's tab handling"),
			"fix the failing test in…"
		);
		assert_eq!(title_from_prompt("\n\n"), "");
		assert_eq!(
			title_from_prompt("$ cargo test\nwhy does it fail?"),
			"cargo test"
		);
		assert_eq!(
			title_from_prompt(&"x".repeat(40)),
			"xxxxxxxxxxxxxxxxxxxxxxx…"
		);
		assert_eq!(TITLE_MAX_CHARS, 24);

		let mut wb = Workbench::new();
		let named = wb.create_tab(Some("research".to_string())).unwrap();
		let plain = wb.create_tab(None).unwrap();
		assert!(wb.title_from_prompt(plain, "list the tabs"));
		assert_eq!(wb.tabs()[2].title, "list the tabs");
		assert!(
			!wb.title_from_prompt(plain, "something else"),
			"once named, it stays"
		);
		assert_eq!(wb.tabs()[2].title, "list the tabs");
		assert!(
			!wb.title_from_prompt(named, "list the tabs"),
			"a name of its own is kept"
		);
		assert_eq!(wb.tabs()[1].title, "research");
		assert!(!wb.title_from_prompt(9999, "nowhere"));
	}
}
