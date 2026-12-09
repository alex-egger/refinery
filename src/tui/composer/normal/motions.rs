//! Normal-mode cursor motions and their arrow-key aliases.

use crossterm::event::KeyCode;

use super::super::{Composer, VimMode};

impl Composer {
	/// Move the cursor for `h l j k w b e 0 ^ $ G % /` and the arrow keys.
	pub(super) fn handle_motion_key(
		&mut self,
		code: KeyCode,
		count: usize,
		had_explicit_count: bool,
	) -> bool {
		match code {
			KeyCode::Char('h') | KeyCode::Left | KeyCode::Backspace => {
				self.pending.clear();
				let (start, _) = self.current_line_bounds();
				for _ in 0..count {
					if self.cursor > start {
						self.cursor = self.prev_boundary(self.cursor);
					}
				}
			}
			KeyCode::Char('l') | KeyCode::Right | KeyCode::Char(' ') => {
				self.pending.clear();
				let (_, end) = self.current_line_bounds();
				for _ in 0..count {
					if self.cursor < end {
						let next = self.next_boundary(self.cursor);
						if next < end {
							self.cursor = next;
						} else {
							break;
						}
					}
				}
			}
			KeyCode::Char('j') => {
				self.pending.clear();
				for _ in 0..count {
					if !self.move_vertical(1) {
						break;
					}
				}
				self.clamp_normal_cursor();
			}
			KeyCode::Char('k') => {
				self.pending.clear();
				for _ in 0..count {
					if !self.move_vertical(-1) {
						break;
					}
				}
				self.clamp_normal_cursor();
			}
			KeyCode::Up => {
				self.pending.clear();
				if !self.move_vertical(-1) {
					self.history_prev();
				}
				self.clamp_normal_cursor();
			}
			KeyCode::Down => {
				self.pending.clear();
				if !self.move_vertical(1) {
					self.history_next();
				}
				self.clamp_normal_cursor();
			}
			KeyCode::Char('w') | KeyCode::Char('W') => {
				self.pending.clear();
				for _ in 0..count {
					self.cursor = self.next_word_start(self.cursor);
				}
				self.clamp_normal_cursor();
			}
			KeyCode::Char('b') | KeyCode::Char('B') => {
				self.pending.clear();
				for _ in 0..count {
					self.cursor = self.prev_word_start(self.cursor);
				}
				self.clamp_normal_cursor();
			}
			KeyCode::Char('e') | KeyCode::Char('E') => {
				self.pending.clear();
				for _ in 0..count {
					self.cursor = self.next_word_end(self.cursor);
				}
				self.clamp_normal_cursor();
			}
			KeyCode::Char('0') | KeyCode::Home => {
				self.pending.clear();
				self.move_line_start();
			}
			KeyCode::Char('^') | KeyCode::Char('_') => {
				self.pending.clear();
				self.move_first_non_blank();
				self.clamp_normal_cursor();
			}
			KeyCode::Char('$') | KeyCode::End => {
				self.pending.clear();
				self.move_line_end();
				self.clamp_normal_cursor();
			}
			KeyCode::Char('G') => {
				self.pending.clear();
				if had_explicit_count {
					self.goto_line_1based(count);
				} else {
					self.cursor = self.text.len();
					self.move_first_non_blank();
				}
				self.clamp_normal_cursor();
			}
			KeyCode::Char('%') => {
				self.pending.clear();
				if let Some(matching) = self.find_matching_bracket() {
					self.cursor = matching;
				}
			}
			KeyCode::Char('/') => {
				// Quick shortcut: `/` on an empty buffer enters Insert mode with `/` ready for slash commands!
				self.pending.clear();
				if self.text.is_empty() {
					self.mode = VimMode::Insert;
					self.insert_char('/');
				}
			}
			_ => return false,
		}
		true
	}
}
