//! Modal Vim + Readline multiline prompt editor (`Composer`).
//!
//! Submodules:
//! - [`modes`]: Escape, Insert mode (Readline shortcuts), `:command` Ex mode, and submission.
//! - [`normal`]: Vim Normal mode motions, count prefixes, `f/F/t/T`/`r`/`Z` chords, and operators.
//! - [`editing`]: Undo/redo stacks, yank/paste registers, character/line edits, and prompt history.
//! - [`motions`]: UTF-8 boundaries, word scanners, character find, and `%` bracket matching.
//! - [`visual`]: Soft-wrapped visual line layout and terminal cursor coordinates.
//! - [`complete`]: The list `@` and `$ ` open while they are typed, and what a chosen entry puts
//!   in the draft.
//! - [`images`]: Images read from the clipboard, waiting in the draft for the next prompt.

mod complete;
mod editing;
mod images;
mod modes;
mod motions;
mod normal;
mod visual;

use std::sync::Arc;

use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

use super::workbench::{CMD_OPS, CMD_PALETTE, CMD_TAB_NEW, CMD_TAB_NEXT, CMD_TAB_PREV};
use complete::Completion;
pub use complete::Sources;
use refinery_image::clipboard::ClipboardImage;

const MAX_UNDO_ENTRIES: usize = 100;

/// Active modal editing state of [`Composer`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VimMode {
	#[default]
	Insert,
	Normal,
	Command,
}

/// High-level action emitted by [`Composer::handle_key`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ComposerAction {
	None,
	/// Submit user prompt (recorded in composer history).
	Submit(String),
	/// Execute a slash/ex command without clobbering an unsent prompt draft.
	Command(String),
	/// Request cancellation of an active streaming turn (`Esc` in Normal mode).
	CancelStream,
	/// Skip an active `429` / transient backoff sleep and retry immediately (`Alt+R` or `:retry`).
	RetryNow,
	/// `Ctrl+C` interrupt (cancel active turn, clear draft, or exit when idle & empty).
	Interrupt,
	/// Exit the harness (`Ctrl+D` on empty buffer or `ZQ`).
	Exit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PendingOp {
	Delete,
	Change,
	Yank,
	GPrefix,
	ZPrefix,
	ReplaceChar,
	FindChar { forward: bool, till: bool },
}

#[derive(Debug, Clone, Default)]
struct PendingNormal {
	pub count: Option<usize>,
	pub op: Option<PendingOp>,
}

impl PendingNormal {
	pub fn clear(&mut self) {
		self.count = None;
		self.op = None;
	}

	pub fn is_active(&self) -> bool {
		self.count.is_some() || self.op.is_some()
	}

	pub fn effective_count(&self) -> usize {
		self.count.unwrap_or(1).max(1)
	}

	pub fn push_digit(&mut self, digit: usize) {
		let next = self
			.count
			.unwrap_or(0)
			.saturating_mul(10)
			.saturating_add(digit)
			.min(999);
		self.count = Some(next);
	}

	pub fn display(&self) -> Option<String> {
		if !self.is_active() {
			return None;
		}
		let mut s = String::new();
		if let Some(c) = self.count {
			s.push_str(&c.to_string());
		}
		if let Some(op) = self.op {
			match op {
				PendingOp::Delete => s.push('d'),
				PendingOp::Change => s.push('c'),
				PendingOp::Yank => s.push('y'),
				PendingOp::GPrefix => s.push('g'),
				PendingOp::ZPrefix => s.push('Z'),
				PendingOp::ReplaceChar => s.push('r'),
				PendingOp::FindChar {
					forward: true,
					till: false,
				} => s.push('f'),
				PendingOp::FindChar {
					forward: false,
					till: false,
				} => s.push('F'),
				PendingOp::FindChar {
					forward: true,
					till: true,
				} => s.push('t'),
				PendingOp::FindChar {
					forward: false,
					till: true,
				} => s.push('T'),
			}
		}
		Some(s)
	}
}

#[derive(Debug, Clone, Default)]
struct YankBuffer {
	pub text: String,
	pub linewise: bool,
}

/// UTF-8 cursor-aware modal input buffer with Vim motions/operators, undo/redo, and history.
#[derive(Debug, Default)]
pub struct Composer {
	text: String,
	cursor: usize,
	mode: VimMode,
	pending: PendingNormal,
	cmd_text: String,
	cmd_cursor: usize,
	yank: YankBuffer,
	undo_stack: Vec<(String, usize)>,
	redo_stack: Vec<(String, usize)>,
	history: Vec<String>,
	history_idx: Option<usize>,
	draft_stash: String,
	/// What `@` and `$ ` offer: handed over by the host.
	sources: Arc<Sources>,
	completion: Option<Completion>,
	/// Images read from the clipboard, to go with the next prompt sent.
	attachments: Vec<ClipboardImage>,
}

impl Composer {
	pub fn is_empty(&self) -> bool {
		self.text.is_empty()
	}

	pub fn mode(&self) -> VimMode {
		self.mode
	}

	/// Pending Vim operator/count chord (e.g. `"2d"`, `"g"`, `"f"`) for statusline display.
	pub fn pending_keys(&self) -> Option<String> {
		self.pending.display()
	}

	/// 1-based `(line, col)` cursor coordinates for statusline telemetry.
	pub fn cursor_line_col(&self) -> (usize, usize) {
		if self.mode == VimMode::Command {
			let col = self.cmd_text[..self.cmd_cursor].chars().count() + 2;
			return (1, col);
		}
		let before = &self.text[..self.cursor];
		let line = before.bytes().filter(|&b| b == b'\n').count() + 1;
		let line_start = before.rfind('\n').map(|i| i + 1).unwrap_or(0);
		let col = self.text[line_start..self.cursor].chars().count() + 1;
		(line, col)
	}

	/// Active `(1-based_index, total)` position when browsing history.
	pub fn history_position(&self) -> Option<(usize, usize)> {
		self.history_idx.map(|i| (i + 1, self.history.len()))
	}

	pub fn clear(&mut self) {
		if !self.text.is_empty() {
			self.push_undo();
		}
		self.text.clear();
		self.cursor = 0;
		self.history_idx = None;
		self.pending.clear();
		self.cmd_text.clear();
		self.cmd_cursor = 0;
		self.mode = VimMode::Insert;
		self.completion = None;
	}

	pub fn insert_paste(&mut self, pasted: &str) {
		let normalized = pasted.replace("\r\n", "\n").replace('\r', "\n");
		if normalized.is_empty() {
			return;
		}
		if self.mode == VimMode::Command {
			let single = normalized.replace('\n', " ");
			self.cmd_text.insert_str(self.cmd_cursor, &single);
			self.cmd_cursor += single.len();
			return;
		}
		self.push_undo();
		if self.mode == VimMode::Normal && !self.text.is_empty() {
			self.mode = VimMode::Insert;
		}
		self.text.insert_str(self.cursor, &normalized);
		self.cursor += normalized.len();
	}

	pub fn handle_key(&mut self, key: KeyEvent) -> ComposerAction {
		if key.kind == KeyEventKind::Release {
			return ComposerAction::None;
		}

		let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);

		// Global Ctrl+C interrupt from any mode
		if ctrl && key.code == KeyCode::Char('c') {
			self.pending.clear();
			return ComposerAction::Interrupt;
		}

		// Alt+R skips an active rate-limit backoff timer immediately from any mode
		if key.modifiers.contains(KeyModifiers::ALT)
			&& matches!(key.code, KeyCode::Char('r' | 'R'))
		{
			self.pending.clear();
			return ComposerAction::RetryNow;
		}

		// Workbench chrome keys are global and wire through the existing command action.
		let alt = key.modifiers.contains(KeyModifiers::ALT);
		let workbench_command = match key.code {
			KeyCode::F(2) if !ctrl && !alt => Some(CMD_PALETTE),
			KeyCode::F(3) if !ctrl && !alt => Some(CMD_OPS),
			KeyCode::Char('t') if ctrl && !alt => Some(CMD_TAB_NEW),
			KeyCode::Tab if ctrl && !alt => Some(CMD_TAB_NEXT),
			KeyCode::BackTab => Some(CMD_TAB_PREV),
			_ => None,
		};
		if let Some(command) = workbench_command {
			self.pending.clear();
			return ComposerAction::Command(command.to_string());
		}

		// The list `@` or `$ ` opened takes the first key that is its own, Esc included.
		if let Some(action) = self.handle_completion_key(key) {
			return action;
		}

		// Ctrl+[ is equivalent to Esc in all terminals/Vim
		if key.code == KeyCode::Esc || (ctrl && key.code == KeyCode::Char('[')) {
			return self.handle_escape();
		}

		match self.mode {
			VimMode::Insert => {
				let action = self.handle_insert_key(key);
				if self.mode == VimMode::Insert {
					self.rescan();
				} else {
					self.completion = None;
				}
				action
			}
			VimMode::Normal => {
				self.completion = None;
				self.handle_normal_key(key)
			}
			VimMode::Command => {
				self.completion = None;
				self.handle_command_key(key)
			}
		}
	}
}

#[cfg(test)]
mod tests;
