//! Vim Normal mode key handling, count prefixes, character-find chords, and operator motions.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::{
	super::workbench::{CMD_TAB_NEXT, CMD_TAB_PREV},
	Composer, ComposerAction, PendingOp, VimMode,
};

impl Composer {
	pub(super) fn handle_normal_key(&mut self, key: KeyEvent) -> ComposerAction {
		let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
		let alt = key.modifiers.contains(KeyModifiers::ALT);
		let shift = key.modifiers.contains(KeyModifiers::SHIFT);

		// Handle character argument for `r<ch>` and `f/F/t/T<ch>` first
		if let Some(op) = self.pending.op {
			match op {
				PendingOp::ReplaceChar => {
					if let KeyCode::Char(ch) = key.code
						&& !ctrl
					{
						let n = self.pending.effective_count();
						self.pending.clear();
						self.replace_chars_under_cursor(ch, n);
					} else {
						self.pending.clear();
					}
					return ComposerAction::None;
				}
				PendingOp::FindChar { forward, till } => {
					if let KeyCode::Char(ch) = key.code
						&& !ctrl
					{
						let count = self.pending.effective_count();
						self.pending.clear();
						if let Some(target) = self.find_char_on_line(ch, forward, till, count)
						{
							self.cursor = target;
							self.clamp_normal_cursor();
						}
					} else {
						self.pending.clear();
					}
					return ComposerAction::None;
				}
				PendingOp::ZPrefix => {
					self.pending.clear();
					match key.code {
						KeyCode::Char('Z') => {
							if self.text.trim().is_empty() {
								return ComposerAction::Exit;
							}
							return self.submit_buffer();
						}
						KeyCode::Char('Q') => return ComposerAction::Exit,
						_ => return ComposerAction::None,
					}
				}
				_ => {}
			}
		}

		// Ctrl shortcuts in Normal mode
		if ctrl {
			match key.code {
				KeyCode::Char('r') => {
					self.pending.clear();
					self.redo();
				}
				KeyCode::Char('p') => {
					self.pending.clear();
					self.history_prev();
					self.clamp_normal_cursor();
				}
				KeyCode::Char('n') => {
					self.pending.clear();
					self.history_next();
					self.clamp_normal_cursor();
				}
				KeyCode::Char('j') => {
					self.pending.clear();
					self.push_undo();
					self.mode = VimMode::Insert;
					self.insert_char('\n');
				}
				KeyCode::Char('d') if self.text.is_empty() => return ComposerAction::Exit,
				_ => {}
			}
			return ComposerAction::None;
		}

		// Alt/Shift+Enter inserts newline and enters Insert mode; plain Enter submits prompt
		if key.code == KeyCode::Enter {
			self.pending.clear();
			if alt || shift {
				self.push_undo();
				self.mode = VimMode::Insert;
				self.insert_char('\n');
				return ComposerAction::None;
			}
			return self.submit_buffer();
		}

		// Numeric count accumulation (`1..=9`, or `0` if count already started)
		if let KeyCode::Char(d @ '0'..='9') = key.code
			&& (d != '0' || self.pending.count.is_some())
		{
			self.pending.push_digit((d as u8 - b'0') as usize);
			return ComposerAction::None;
		}

		// Handle `g` prefix (`gg`, `ge`)
		if self.pending.op == Some(PendingOp::GPrefix) {
			let has_explicit_count = self.pending.count.is_some();
			let n = self.pending.effective_count();
			self.pending.clear();
			match key.code {
				KeyCode::Char('g') => {
					if has_explicit_count {
						self.goto_line_1based(n);
					} else {
						self.cursor = 0;
						self.move_first_non_blank();
					}
					self.clamp_normal_cursor();
				}
				KeyCode::Char('e') => {
					for _ in 0..n {
						self.cursor = self.prev_word_start(self.cursor);
					}
					self.clamp_normal_cursor();
				}
				// `2gt` is the second tab and `2gT` two tabs back, as in vim.
				KeyCode::Char('t') => {
					return ComposerAction::Command(if has_explicit_count {
						format!("{CMD_TAB_NEXT} {n}")
					} else {
						CMD_TAB_NEXT.to_string()
					});
				}
				KeyCode::Char('T') => {
					return ComposerAction::Command(if has_explicit_count {
						format!("{CMD_TAB_PREV} {n}")
					} else {
						CMD_TAB_PREV.to_string()
					});
				}
				_ => {}
			}
			return ComposerAction::None;
		}

		// Handle operator-pending motions (`d<motion>`, `c<motion>`, `y<motion>`)
		if let Some(op @ (PendingOp::Delete | PendingOp::Change | PendingOp::Yank)) =
			self.pending.op
		{
			return self.handle_operator_motion(op, key);
		}

		let count = self.pending.effective_count();
		let had_explicit_count = self.pending.count.is_some();

		match key.code {
			// Mode switches into Insert / Command
			KeyCode::Char(':') => {
				self.pending.clear();
				self.cmd_text.clear();
				self.cmd_cursor = 0;
				self.mode = VimMode::Command;
			}
			KeyCode::Char('i') => {
				self.pending.clear();
				self.mode = VimMode::Insert;
			}
			KeyCode::Char('I') => {
				self.pending.clear();
				self.move_first_non_blank();
				self.mode = VimMode::Insert;
			}
			KeyCode::Char('a') => {
				self.pending.clear();
				let (_, end) = self.current_line_bounds();
				if self.cursor < end {
					self.cursor = self.next_boundary(self.cursor);
				}
				self.mode = VimMode::Insert;
			}
			KeyCode::Char('A') => {
				self.pending.clear();
				self.move_line_end();
				self.mode = VimMode::Insert;
			}
			KeyCode::Char('o') => {
				self.pending.clear();
				self.push_undo();
				let (_, end) = self.current_line_bounds();
				self.text.insert(end, '\n');
				self.cursor = end + 1;
				self.mode = VimMode::Insert;
			}
			KeyCode::Char('O') => {
				self.pending.clear();
				self.push_undo();
				let (start, _) = self.current_line_bounds();
				self.text.insert(start, '\n');
				self.cursor = start;
				self.mode = VimMode::Insert;
			}
			KeyCode::Char('s') => {
				self.pending.clear();
				self.push_undo();
				self.delete_n_chars_forward(count, true);
				self.mode = VimMode::Insert;
			}
			KeyCode::Char('S') => {
				self.pending.clear();
				self.change_current_lines(count);
			}
			KeyCode::Char('C') => {
				self.pending.clear();
				self.push_undo();
				let (_, end) = self.current_line_bounds();
				if self.cursor < end {
					self.save_yank(self.text[self.cursor..end].to_string(), false);
					self.text.replace_range(self.cursor..end, "");
				}
				self.mode = VimMode::Insert;
			}

			// Operators & Pending prefixes
			KeyCode::Char('d') => {
				self.pending.op = Some(PendingOp::Delete);
				return ComposerAction::None;
			}
			KeyCode::Char('c') => {
				self.pending.op = Some(PendingOp::Change);
				return ComposerAction::None;
			}
			KeyCode::Char('y') => {
				self.pending.op = Some(PendingOp::Yank);
				return ComposerAction::None;
			}
			KeyCode::Char('g') => {
				self.pending.op = Some(PendingOp::GPrefix);
				return ComposerAction::None;
			}
			KeyCode::Char('Z') => {
				self.pending.op = Some(PendingOp::ZPrefix);
				return ComposerAction::None;
			}
			KeyCode::Char('r') => {
				self.pending.op = Some(PendingOp::ReplaceChar);
				return ComposerAction::None;
			}
			KeyCode::Char('f') => {
				self.pending.op = Some(PendingOp::FindChar {
					forward: true,
					till: false,
				});
				return ComposerAction::None;
			}
			KeyCode::Char('F') => {
				self.pending.op = Some(PendingOp::FindChar {
					forward: false,
					till: false,
				});
				return ComposerAction::None;
			}
			KeyCode::Char('t') => {
				self.pending.op = Some(PendingOp::FindChar {
					forward: true,
					till: true,
				});
				return ComposerAction::None;
			}
			KeyCode::Char('T') => {
				self.pending.op = Some(PendingOp::FindChar {
					forward: false,
					till: true,
				});
				return ComposerAction::None;
			}

			// Immediate Normal-mode edits
			KeyCode::Char('D') => {
				self.pending.clear();
				let (_, end) = self.current_line_bounds();
				if self.cursor < end {
					self.push_undo();
					self.save_yank(self.text[self.cursor..end].to_string(), false);
					self.text.replace_range(self.cursor..end, "");
					self.clamp_normal_cursor();
				}
			}
			KeyCode::Char('Y') => {
				self.pending.clear();
				self.yank_current_lines(count);
			}
			KeyCode::Char('x') | KeyCode::Delete => {
				self.pending.clear();
				if !self.text.is_empty() {
					self.push_undo();
					self.delete_n_chars_forward(count, true);
					self.clamp_normal_cursor();
				}
			}
			KeyCode::Char('X') => {
				self.pending.clear();
				let (start, _) = self.current_line_bounds();
				if self.cursor > start {
					self.push_undo();
					let mut cut = self.cursor;
					for _ in 0..count {
						if cut <= start {
							break;
						}
						cut = self.prev_boundary(cut);
					}
					self.save_yank(self.text[cut..self.cursor].to_string(), false);
					self.text.replace_range(cut..self.cursor, "");
					self.cursor = cut;
					self.clamp_normal_cursor();
				}
			}
			KeyCode::Char('p') => {
				self.pending.clear();
				self.paste_yank(true, count);
			}
			KeyCode::Char('P') => {
				self.pending.clear();
				self.paste_yank(false, count);
			}
			KeyCode::Char('u') => {
				self.pending.clear();
				self.undo();
			}
			KeyCode::Char('J') => {
				self.pending.clear();
				self.join_lines(count);
			}
			KeyCode::Char('~') => {
				self.pending.clear();
				self.toggle_case_under_cursor(count);
			}

			// Normal-mode motions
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
			_ => {
				self.pending.clear();
			}
		}

		ComposerAction::None
	}

	fn handle_operator_motion(&mut self, op: PendingOp, key: KeyEvent) -> ComposerAction {
		let count = self.pending.effective_count();

		// Linewise doubled operators: `dd`, `cc`, `yy`
		let is_double = matches!(
			(op, key.code),
			(PendingOp::Delete, KeyCode::Char('d'))
				| (PendingOp::Change, KeyCode::Char('c'))
				| (PendingOp::Yank, KeyCode::Char('y'))
		);
		if is_double {
			self.pending.clear();
			match op {
				PendingOp::Delete => self.delete_current_lines(count),
				PendingOp::Change => self.change_current_lines(count),
				PendingOp::Yank => self.yank_current_lines(count),
				_ => {}
			}
			return ComposerAction::None;
		}

		// Compute `[lo, hi)` byte span for standard motions
		let origin = self.cursor;
		let (line_start, line_end) = self.current_line_bounds();
		let range_opt: Option<(usize, usize)> = match key.code {
			KeyCode::Char('w') | KeyCode::Char('W') => {
				let mut target = origin;
				for _ in 0..count {
					// For `cw`, stop cleanly at end of current word like Vim rather than eating trailing space
					target = if op == PendingOp::Change {
						let end_char = self.next_word_end(target);
						self.next_boundary(end_char)
					} else {
						self.next_word_start(target)
					};
				}
				Some((origin.min(target), origin.max(target)))
			}
			KeyCode::Char('e') | KeyCode::Char('E') => {
				let mut target = origin;
				for _ in 0..count {
					target = self.next_word_end(target);
				}
				let hi = self.next_boundary(target);
				Some((origin.min(hi), origin.max(hi)))
			}
			KeyCode::Char('b') | KeyCode::Char('B') => {
				let mut target = origin;
				for _ in 0..count {
					target = self.prev_word_start(target);
				}
				Some((target.min(origin), origin.max(target)))
			}
			KeyCode::Char('$') | KeyCode::End => Some((origin, line_end)),
			KeyCode::Char('0') | KeyCode::Home => Some((line_start, origin)),
			KeyCode::Char('^') | KeyCode::Char('_') => {
				let first = self.first_non_blank_offset(line_start, line_end);
				Some((first.min(origin), first.max(origin)))
			}
			KeyCode::Char('G') => Some((line_start, self.text.len())),
			KeyCode::Char('h') | KeyCode::Left => {
				let mut target = origin;
				for _ in 0..count {
					if target > line_start {
						target = self.prev_boundary(target);
					}
				}
				Some((target, origin))
			}
			KeyCode::Char('l') | KeyCode::Right => {
				let mut target = origin;
				for _ in 0..count {
					if target < line_end {
						target = self.next_boundary(target);
					}
				}
				Some((origin, target))
			}
			_ => None,
		};

		self.pending.clear();

		if let Some((lo, hi)) = range_opt
			&& lo <= hi
			&& hi <= self.text.len()
		{
			let slice = self.text[lo..hi].to_string();
			match op {
				PendingOp::Yank => {
					self.save_yank(slice, false);
					self.cursor = lo;
					self.clamp_normal_cursor();
				}
				PendingOp::Delete => {
					if lo < hi {
						self.push_undo();
						self.save_yank(slice, false);
						self.text.replace_range(lo..hi, "");
						self.cursor = lo;
						self.clamp_normal_cursor();
					}
				}
				PendingOp::Change => {
					self.push_undo();
					if lo < hi {
						self.save_yank(slice, false);
						self.text.replace_range(lo..hi, "");
					}
					self.cursor = lo;
					self.mode = VimMode::Insert;
				}
				_ => {}
			}
		}

		ComposerAction::None
	}
}
