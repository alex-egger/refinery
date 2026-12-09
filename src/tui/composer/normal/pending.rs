//! Normal-mode chord arguments, control shortcuts, Enter, and count accumulation.

use crossterm::event::{KeyCode, KeyEvent};

use super::super::{Composer, ComposerAction, PendingOp, VimMode};
use crate::tui::workbench::{CMD_TAB_NEXT, CMD_TAB_PREV};

impl Composer {
	/// Consume the argument of a pending `r`, `f`/`F`/`t`/`T`, or `Z` chord.
	///
	/// Returns `None` when no chord is waiting, so the caller can keep reading the key as a
	/// fresh Normal-mode binding.
	pub(super) fn handle_pending_argument(
		&mut self,
		key: KeyEvent,
		ctrl: bool,
	) -> Option<ComposerAction> {
		let op = self.pending.op?;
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
				Some(ComposerAction::None)
			}
			PendingOp::FindChar { forward, till } => {
				if let KeyCode::Char(ch) = key.code
					&& !ctrl
				{
					let count = self.pending.effective_count();
					self.pending.clear();
					if let Some(target) = self.find_char_on_line(ch, forward, till, count) {
						self.cursor = target;
						self.clamp_normal_cursor();
					}
				} else {
					self.pending.clear();
				}
				Some(ComposerAction::None)
			}
			PendingOp::ZPrefix => {
				self.pending.clear();
				match key.code {
					KeyCode::Char('Z') => {
						if self.text.trim().is_empty() {
							Some(ComposerAction::Exit)
						} else {
							Some(self.submit_buffer())
						}
					}
					KeyCode::Char('Q') => Some(ComposerAction::Exit),
					_ => Some(ComposerAction::None),
				}
			}
			_ => None,
		}
	}

	/// `Ctrl` shortcuts in Normal mode; a `Ctrl` key is always consumed here.
	pub(super) fn handle_ctrl_key(&mut self, key: KeyEvent) -> ComposerAction {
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
		ComposerAction::None
	}

	/// Alt/Shift+Enter inserts a newline and enters Insert mode; plain Enter submits the prompt.
	pub(super) fn handle_enter_key(
		&mut self,
		key: KeyEvent,
		alt: bool,
		shift: bool,
	) -> Option<ComposerAction> {
		if key.code != KeyCode::Enter {
			return None;
		}
		self.pending.clear();
		if alt || shift {
			self.push_undo();
			self.mode = VimMode::Insert;
			self.insert_char('\n');
			return Some(ComposerAction::None);
		}
		Some(self.submit_buffer())
	}

	/// Numeric count accumulation (`1..=9`, or `0` once a count has already started).
	pub(super) fn accumulate_count(&mut self, key: KeyEvent) -> bool {
		if let KeyCode::Char(d @ '0'..='9') = key.code
			&& (d != '0' || self.pending.count.is_some())
		{
			self.pending.push_digit((d as u8 - b'0') as usize);
			return true;
		}
		false
	}

	/// The `g` prefix chords (`gg`, `ge`, `gt`, `gT`).
	pub(super) fn handle_g_prefix(&mut self, key: KeyEvent) -> Option<ComposerAction> {
		if self.pending.op != Some(PendingOp::GPrefix) {
			return None;
		}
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
				return Some(ComposerAction::Command(if has_explicit_count {
					format!("{CMD_TAB_NEXT} {n}")
				} else {
					CMD_TAB_NEXT.to_string()
				}));
			}
			KeyCode::Char('T') => {
				return Some(ComposerAction::Command(if has_explicit_count {
					format!("{CMD_TAB_PREV} {n}")
				} else {
					CMD_TAB_PREV.to_string()
				}));
			}
			_ => {}
		}
		Some(ComposerAction::None)
	}

	/// Operator-pending motions (`d<motion>`, `c<motion>`, `y<motion>`).
	pub(super) fn handle_operator_pending(&mut self, key: KeyEvent) -> Option<ComposerAction> {
		match self.pending.op {
			Some(op @ (PendingOp::Delete | PendingOp::Change | PendingOp::Yank)) => {
				Some(self.handle_operator_motion(op, key))
			}
			_ => None,
		}
	}
}
