//! Undo/redo stacks, yank/paste registers, character/line mutations, and prompt history.

use super::{Composer, MAX_UNDO_ENTRIES, VimMode, YankBuffer, motions::prev_str_boundary};

impl Composer {
	pub(super) fn push_undo(&mut self) {
		if self
			.undo_stack
			.last()
			.is_some_and(|(prev, _)| prev == &self.text)
		{
			return;
		}
		if self.undo_stack.len() >= MAX_UNDO_ENTRIES {
			self.undo_stack.remove(0);
		}
		self.undo_stack.push((self.text.clone(), self.cursor));
		self.redo_stack.clear();
	}

	pub(super) fn undo(&mut self) {
		if let Some((prev_text, prev_cur)) = self.undo_stack.pop() {
			self.redo_stack.push((self.text.clone(), self.cursor));
			self.text = prev_text;
			self.cursor = prev_cur.min(self.text.len());
			self.clamp_normal_cursor();
		}
	}

	pub(super) fn redo(&mut self) {
		if let Some((next_text, next_cur)) = self.redo_stack.pop() {
			self.undo_stack.push((self.text.clone(), self.cursor));
			self.text = next_text;
			self.cursor = next_cur.min(self.text.len());
			self.clamp_normal_cursor();
		}
	}

	pub(super) fn save_yank(&mut self, text: String, linewise: bool) {
		if !text.is_empty() {
			self.yank = YankBuffer { text, linewise };
		}
	}

	fn nth_line_end(&self, from_start: usize, line_count: usize) -> usize {
		let mut pos = from_start;
		for idx in 0..line_count {
			match self.text[pos..].find('\n') {
				Some(off) => {
					pos += off;
					if idx + 1 < line_count {
						pos += 1;
					}
				}
				None => return self.text.len(),
			}
		}
		pos
	}

	pub(super) fn yank_current_lines(&mut self, count: usize) {
		let (start, _) = self.current_line_bounds();
		let end = self.nth_line_end(start, count);
		self.save_yank(self.text[start..end].to_string(), true);
	}

	pub(super) fn delete_current_lines(&mut self, count: usize) {
		self.push_undo();
		let (start, _) = self.current_line_bounds();
		let end = self.nth_line_end(start, count);
		self.save_yank(self.text[start..end].to_string(), true);

		if end < self.text.len() {
			self.text.replace_range(start..=end, "");
			self.cursor = start.min(self.text.len());
		} else if start > 0 {
			self.text.replace_range((start - 1)..end, "");
			self.cursor = (start - 1).min(self.text.len());
			let (new_start, _) = self.current_line_bounds();
			self.cursor = new_start;
		} else {
			self.text.clear();
			self.cursor = 0;
		}
		self.move_first_non_blank();
		self.clamp_normal_cursor();
	}

	pub(super) fn change_current_lines(&mut self, count: usize) {
		self.push_undo();
		let (start, _) = self.current_line_bounds();
		let end = self.nth_line_end(start, count);
		self.save_yank(self.text[start..end].to_string(), true);
		self.text.replace_range(start..end, "");
		self.cursor = start;
		self.mode = VimMode::Insert;
	}

	pub(super) fn paste_yank(&mut self, after: bool, count: usize) {
		if self.yank.text.is_empty() {
			return;
		}
		self.push_undo();
		let payload = self.yank.text.clone();

		if self.yank.linewise {
			let repeated = std::iter::repeat_n(payload.as_str(), count)
				.collect::<Vec<_>>()
				.join("\n");
			if after {
				let (_, end) = self.current_line_bounds();
				let ins = if self.text.is_empty() {
					repeated
				} else {
					format!("\n{repeated}")
				};
				self.text.insert_str(end, &ins);
				self.cursor = if end < self.text.len() && self.text.as_bytes()[end] == b'\n' {
					end + 1
				} else {
					end
				};
			} else {
				let (start, _) = self.current_line_bounds();
				let ins = if self.text.is_empty() {
					repeated
				} else {
					format!("{repeated}\n")
				};
				self.text.insert_str(start, &ins);
				self.cursor = start;
			}
			self.move_first_non_blank();
			self.clamp_normal_cursor();
		} else {
			let repeated = payload.repeat(count);
			let (_, end) = self.current_line_bounds();
			let insert_at = if after && self.cursor < end {
				self.next_boundary(self.cursor)
			} else {
				self.cursor
			};
			self.text.insert_str(insert_at, &repeated);
			self.cursor = prev_str_boundary(&self.text, insert_at + repeated.len());
			self.clamp_normal_cursor();
		}
	}

	pub(super) fn insert_char(&mut self, ch: char) {
		self.text.insert(self.cursor, ch);
		self.cursor += ch.len_utf8();
	}

	pub(super) fn delete_backward(&mut self) {
		if self.cursor > 0 {
			let prev = self.prev_boundary(self.cursor);
			self.text.replace_range(prev..self.cursor, "");
			self.cursor = prev;
		}
	}

	pub(super) fn delete_forward(&mut self) {
		if self.cursor < self.text.len() {
			let next = self.next_boundary(self.cursor);
			self.text.replace_range(self.cursor..next, "");
		}
	}

	pub(super) fn delete_n_chars_forward(&mut self, count: usize, yank: bool) {
		let (_, end) = self.current_line_bounds();
		if self.cursor >= end {
			return;
		}
		let mut hi = self.cursor;
		for _ in 0..count {
			if hi >= end {
				break;
			}
			hi = self.next_boundary(hi);
		}
		if yank {
			self.save_yank(self.text[self.cursor..hi].to_string(), false);
		}
		self.text.replace_range(self.cursor..hi, "");
	}

	pub(super) fn replace_chars_under_cursor(&mut self, replacement: char, count: usize) {
		let (_, end) = self.current_line_bounds();
		let avail = self.text[self.cursor..end].chars().count();
		if avail < count || count == 0 {
			return;
		}
		self.push_undo();
		let mut hi = self.cursor;
		for _ in 0..count {
			hi = self.next_boundary(hi);
		}
		let rep_str: String = std::iter::repeat_n(replacement, count).collect();
		self.text.replace_range(self.cursor..hi, &rep_str);
		self.cursor = prev_str_boundary(&self.text, self.cursor + rep_str.len());
		self.clamp_normal_cursor();
	}

	pub(super) fn toggle_case_under_cursor(&mut self, count: usize) {
		let (_, end) = self.current_line_bounds();
		if self.cursor >= end {
			return;
		}
		self.push_undo();
		let mut hi = self.cursor;
		let mut toggled = String::new();
		for _ in 0..count {
			if hi >= end {
				break;
			}
			let next = self.next_boundary(hi);
			for ch in self.text[hi..next].chars() {
				if ch.is_lowercase() {
					toggled.extend(ch.to_uppercase());
				} else {
					toggled.extend(ch.to_lowercase());
				}
			}
			hi = next;
		}
		self.text.replace_range(self.cursor..hi, &toggled);
		self.cursor = (self.cursor + toggled.len()).min(end);
		self.clamp_normal_cursor();
	}

	pub(super) fn join_lines(&mut self, count: usize) {
		self.push_undo();
		for _ in 0..count {
			let (_, end) = self.current_line_bounds();
			if end >= self.text.len() {
				break;
			}
			let next_line_start = end + 1;
			let next_non_ws = self.text[next_line_start..]
				.char_indices()
				.take_while(|(_, c)| *c != '\n' && c.is_whitespace())
				.last()
				.map(|(off, c)| next_line_start + off + c.len_utf8())
				.unwrap_or(next_line_start);
			let sep = if end > 0
				&& !self.text[..end].ends_with(char::is_whitespace)
				&& next_non_ws < self.text.len()
				&& !self.text[next_non_ws..].starts_with('\n')
			{
				" "
			} else {
				""
			};
			self.text.replace_range(end..next_non_ws, sep);
			self.cursor = end;
		}
		self.clamp_normal_cursor();
	}

	pub(super) fn kill_line_backward(&mut self) {
		let (start, _) = self.current_line_bounds();
		if self.cursor > start {
			self.text.replace_range(start..self.cursor, "");
			self.cursor = start;
		}
	}

	pub(super) fn kill_line_forward(&mut self) {
		let (_, end) = self.current_line_bounds();
		if self.cursor < end {
			self.text.replace_range(self.cursor..end, "");
		} else if self.cursor < self.text.len() {
			self.delete_forward();
		}
	}

	pub(super) fn delete_word_backward(&mut self) {
		if self.cursor == 0 {
			return;
		}
		let before = &self.text[..self.cursor];
		let trimmed = before.trim_end_matches(|c: char| c.is_whitespace() && c != '\n');
		let target = if trimmed.len() < before.len() && trimmed.ends_with('\n') {
			trimmed.len()
		} else {
			trimmed
				.rfind(|c: char| c.is_whitespace() || c == '/' || c == '.' || c == '_')
				.map(|idx| {
					let ch_len = trimmed[idx..]
						.chars()
						.next()
						.map(char::len_utf8)
						.unwrap_or(1);
					(idx + ch_len).min(trimmed.len())
				})
				.unwrap_or(0)
		};
		let cut = if target == self.cursor {
			self.prev_boundary(self.cursor)
		} else {
			target
		};
		self.text.replace_range(cut..self.cursor, "");
		self.cursor = cut;
	}

	pub(super) fn history_prev(&mut self) {
		if self.history.is_empty() {
			return;
		}
		let next_idx = match self.history_idx {
			None => {
				self.draft_stash = self.text.clone();
				self.history.len() - 1
			}
			Some(0) => 0,
			Some(i) => i - 1,
		};
		self.history_idx = Some(next_idx);
		self.text = self.history[next_idx].clone();
		self.cursor = self.text.len();
	}

	pub(super) fn history_next(&mut self) {
		let Some(i) = self.history_idx else {
			return;
		};
		if i + 1 < self.history.len() {
			self.history_idx = Some(i + 1);
			self.text = self.history[i + 1].clone();
		} else {
			self.history_idx = None;
			self.text = std::mem::take(&mut self.draft_stash);
		}
		self.cursor = self.text.len();
	}
}
