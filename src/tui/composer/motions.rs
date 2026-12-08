//! UTF-8 cursor boundaries, line/vertical navigation, word scanners, character find, and `%` bracket jump.

use super::{Composer, VimMode};

impl Composer {
	pub(super) fn prev_boundary(&self, idx: usize) -> usize {
		prev_str_boundary(&self.text, idx)
	}

	pub(super) fn next_boundary(&self, idx: usize) -> usize {
		next_str_boundary(&self.text, idx)
	}

	pub(super) fn clamp_normal_cursor(&mut self) {
		if self.mode != VimMode::Normal {
			return;
		}
		self.cursor = self.cursor.min(self.text.len());
		let (start, end) = self.current_line_bounds();
		if self.cursor >= end && end > start {
			self.cursor = self.prev_boundary(end);
		}
	}

	pub(super) fn move_left(&mut self) {
		self.cursor = self.prev_boundary(self.cursor);
	}

	pub(super) fn move_right(&mut self) {
		self.cursor = self.next_boundary(self.cursor);
	}

	pub(super) fn current_line_bounds(&self) -> (usize, usize) {
		let start = self.text[..self.cursor]
			.rfind('\n')
			.map(|i| i + 1)
			.unwrap_or(0);
		let end = self.text[self.cursor..]
			.find('\n')
			.map(|off| self.cursor + off)
			.unwrap_or(self.text.len());
		(start, end)
	}

	pub(super) fn first_non_blank_offset(&self, start: usize, end: usize) -> usize {
		self.text[start..end]
			.char_indices()
			.find(|(_, c)| !c.is_whitespace())
			.map(|(off, _)| start + off)
			.unwrap_or(start)
	}

	pub(super) fn move_first_non_blank(&mut self) {
		let (start, end) = self.current_line_bounds();
		self.cursor = self.first_non_blank_offset(start, end);
	}

	pub(super) fn move_line_start(&mut self) {
		let (start, _) = self.current_line_bounds();
		self.cursor = start;
	}

	pub(super) fn move_line_end(&mut self) {
		let (_, end) = self.current_line_bounds();
		self.cursor = end;
	}

	pub(super) fn goto_line_1based(&mut self, target_line: usize) {
		let want = target_line.saturating_sub(1);
		let mut cur_line = 0usize;
		let mut line_start = 0usize;
		for (idx, b) in self.text.bytes().enumerate() {
			if cur_line == want {
				break;
			}
			if b == b'\n' {
				cur_line += 1;
				line_start = idx + 1;
			}
		}
		self.cursor = line_start.min(self.text.len());
		self.move_first_non_blank();
	}

	pub(super) fn find_char_on_line(
		&self,
		target: char,
		forward: bool,
		till: bool,
		count: usize,
	) -> Option<usize> {
		let (start, end) = self.current_line_bounds();
		if forward {
			let search_from = self.next_boundary(self.cursor).min(end);
			let mut matched_idx = None;
			let mut seen = 0usize;
			for (off, ch) in self.text[search_from..end].char_indices() {
				if ch == target {
					seen += 1;
					matched_idx = Some(search_from + off);
					if seen == count {
						break;
					}
				}
			}
			let pos = matched_idx?;
			Some(if till {
				self.prev_boundary(pos).max(self.cursor)
			} else {
				pos
			})
		} else {
			let mut matches: Vec<usize> = self.text[start..self.cursor]
				.char_indices()
				.filter_map(|(off, ch)| (ch == target).then_some(start + off))
				.collect();
			matches.reverse();
			let pos = *matches
				.get(count.saturating_sub(1))
				.or_else(|| matches.last())?;
			Some(if till {
				self.next_boundary(pos).min(self.cursor)
			} else {
				pos
			})
		}
	}

	pub(super) fn find_matching_bracket(&self) -> Option<usize> {
		let ch = self.text[self.cursor..].chars().next()?;
		let (open, close, forward) = match ch {
			'(' => ('(', ')', true),
			'[' => ('[', ']', true),
			'{' => ('{', '}', true),
			')' => ('(', ')', false),
			']' => ('[', ']', false),
			'}' => ('{', '}', false),
			_ => return None,
		};

		if forward {
			let mut depth = 0usize;
			for (off, c) in self.text[self.cursor..].char_indices() {
				if c == open {
					depth += 1;
				} else if c == close {
					depth = depth.saturating_sub(1);
					if depth == 0 {
						return Some(self.cursor + off);
					}
				}
			}
		} else {
			let mut depth = 0usize;
			for (idx, c) in self.text[..=self.cursor].char_indices().rev() {
				if c == close {
					depth += 1;
				} else if c == open {
					depth = depth.saturating_sub(1);
					if depth == 0 {
						return Some(idx);
					}
				}
			}
		}
		None
	}

	pub(super) fn next_word_start(&self, from: usize) -> usize {
		if from >= self.text.len() {
			return self.text.len();
		}
		let mut iter = self.text[from..].char_indices().peekable();
		let Some((_, first_ch)) = iter.next() else {
			return self.text.len();
		};
		let first_cls = char_class(first_ch);

		if first_cls != CharClass::Whitespace {
			while let Some(&(_, ch)) = iter.peek() {
				if char_class(ch) != first_cls {
					break;
				}
				iter.next();
			}
		}

		while let Some(&(_, ch)) = iter.peek() {
			if !ch.is_whitespace() {
				break;
			}
			iter.next();
		}

		iter.peek()
			.map(|&(off, _)| from + off)
			.unwrap_or(self.text.len())
	}

	pub(super) fn prev_word_start(&self, from: usize) -> usize {
		if from == 0 {
			return 0;
		}
		let mut chars: Vec<(usize, char)> = self.text[..from].char_indices().collect();
		while let Some(&(_, ch)) = chars.last() {
			if !ch.is_whitespace() {
				break;
			}
			chars.pop();
		}
		let Some(&(mut start_idx, last_ch)) = chars.last() else {
			return 0;
		};
		let target_cls = char_class(last_ch);
		chars.pop();
		while let Some(&(idx, ch)) = chars.last() {
			if char_class(ch) != target_cls {
				break;
			}
			start_idx = idx;
			chars.pop();
		}
		start_idx
	}

	pub(super) fn next_word_end(&self, from: usize) -> usize {
		if from >= self.text.len() {
			return self.text.len();
		}
		let step = self.next_boundary(from);
		if step >= self.text.len() {
			return from;
		}
		let mut iter = self.text[step..].char_indices().peekable();
		while let Some(&(_, ch)) = iter.peek() {
			if !ch.is_whitespace() {
				break;
			}
			iter.next();
		}
		let Some((first_off, first_ch)) = iter.next() else {
			return self.prev_boundary(self.text.len());
		};
		let cls = char_class(first_ch);
		let mut end_idx = step + first_off;
		for (off, ch) in iter {
			if char_class(ch) != cls {
				break;
			}
			end_idx = step + off;
		}
		end_idx
	}

	pub(super) fn move_vertical(&mut self, dir: i32) -> bool {
		let (cur_start, cur_end) = self.current_line_bounds();
		let col_chars = self.text[cur_start..self.cursor].chars().count();

		if dir < 0 {
			if cur_start == 0 {
				return false;
			}
			let prev_end = cur_start - 1;
			let prev_start = self.text[..prev_end]
				.rfind('\n')
				.map(|i| i + 1)
				.unwrap_or(0);
			self.cursor =
				byte_offset_at_char(&self.text[prev_start..prev_end], col_chars) + prev_start;
			true
		} else {
			if cur_end >= self.text.len() {
				return false;
			}
			let next_start = cur_end + 1;
			let next_end = self.text[next_start..]
				.find('\n')
				.map(|off| next_start + off)
				.unwrap_or(self.text.len());
			self.cursor =
				byte_offset_at_char(&self.text[next_start..next_end], col_chars) + next_start;
			true
		}
	}
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CharClass {
	Whitespace,
	Word,
	Punct,
}

fn char_class(ch: char) -> CharClass {
	if ch.is_whitespace() {
		CharClass::Whitespace
	} else if ch.is_alphanumeric() || ch == '_' {
		CharClass::Word
	} else {
		CharClass::Punct
	}
}

pub(super) fn prev_str_boundary(s: &str, idx: usize) -> usize {
	if idx == 0 {
		return 0;
	}
	s[..idx.min(s.len())]
		.char_indices()
		.last()
		.map(|(i, _)| i)
		.unwrap_or(0)
}

pub(super) fn next_str_boundary(s: &str, idx: usize) -> usize {
	if idx >= s.len() {
		return s.len();
	}
	let mut iter = s[idx..].char_indices();
	let _ = iter.next();
	iter.next().map(|(off, _)| idx + off).unwrap_or(s.len())
}

fn byte_offset_at_char(s: &str, target_chars: usize) -> usize {
	s.char_indices()
		.nth(target_chars)
		.map(|(idx, _)| idx)
		.unwrap_or(s.len())
}
