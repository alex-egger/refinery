//! Normal-mode mode switches, operator prefixes, immediate edits, and operator motions.

use crossterm::event::{KeyCode, KeyEvent};

use super::super::{Composer, ComposerAction, PendingOp, VimMode};

impl Composer {
	/// Keys that switch out of Normal mode (`: i I a A o O s S C`).
	pub(super) fn handle_mode_switch_key(&mut self, code: KeyCode, count: usize) -> bool {
		match code {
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
			_ => return false,
		}
		true
	}

	/// Keys that arm an operator or chord (`d c y g Z r f F t T`); a pending count survives.
	pub(super) fn handle_operator_prefix_key(&mut self, code: KeyCode) -> bool {
		let op = match code {
			KeyCode::Char('d') => PendingOp::Delete,
			KeyCode::Char('c') => PendingOp::Change,
			KeyCode::Char('y') => PendingOp::Yank,
			KeyCode::Char('g') => PendingOp::GPrefix,
			KeyCode::Char('Z') => PendingOp::ZPrefix,
			KeyCode::Char('r') => PendingOp::ReplaceChar,
			KeyCode::Char('f') => PendingOp::FindChar {
				forward: true,
				till: false,
			},
			KeyCode::Char('F') => PendingOp::FindChar {
				forward: false,
				till: false,
			},
			KeyCode::Char('t') => PendingOp::FindChar {
				forward: true,
				till: true,
			},
			KeyCode::Char('T') => PendingOp::FindChar {
				forward: false,
				till: true,
			},
			_ => return false,
		};
		self.pending.op = Some(op);
		true
	}

	/// Immediate Normal-mode edits (`D Y x/Delete X p P u J ~`).
	pub(super) fn handle_edit_key(&mut self, code: KeyCode, count: usize) -> bool {
		match code {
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
			_ => return false,
		}
		true
	}

	/// Resolve a pending `d`/`c`/`y` against the motion key that follows it.
	pub(super) fn handle_operator_motion(
		&mut self,
		op: PendingOp,
		key: KeyEvent,
	) -> ComposerAction {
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
		let range_opt = self.motion_range(op, key.code, count, origin, line_start, line_end);

		self.pending.clear();

		if let Some((lo, hi)) = range_opt {
			self.apply_operator_range(op, lo, hi);
		}

		ComposerAction::None
	}

	/// The `[lo, hi)` byte span a motion covers when applied from `origin`.
	fn motion_range(
		&mut self,
		op: PendingOp,
		code: KeyCode,
		count: usize,
		origin: usize,
		line_start: usize,
		line_end: usize,
	) -> Option<(usize, usize)> {
		match code {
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
		}
	}

	/// Apply `op` to the byte span `[lo, hi)`, yanking what it removes.
	fn apply_operator_range(&mut self, op: PendingOp, lo: usize, hi: usize) {
		if lo > hi || hi > self.text.len() {
			return;
		}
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
}
