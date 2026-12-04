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
use crate::loop_v1::clipboard::ClipboardImage;
use complete::Completion;
pub(crate) use complete::Sources;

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
mod tests {
	use super::*;

	fn key(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
		KeyEvent::new(code, modifiers)
	}

	fn type_keys(c: &mut Composer, seq: &str) {
		for ch in seq.chars() {
			c.handle_key(key(KeyCode::Char(ch), KeyModifiers::NONE));
		}
	}

	#[test]
	fn handles_utf8_editing_word_deletion_and_multiline_navigation() {
		let mut c = Composer::default();
		c.insert_paste("hello café\nsecond_line");
		assert_eq!(c.mode(), VimMode::Insert);

		c.handle_key(key(KeyCode::Char('w'), KeyModifiers::CONTROL));
		assert_eq!(c.text, "hello café\nsecond_");

		c.handle_key(key(KeyCode::Up, KeyModifiers::NONE));
		c.handle_key(key(KeyCode::End, KeyModifiers::NONE));
		c.handle_key(key(KeyCode::Backspace, KeyModifiers::NONE));
		assert_eq!(c.text, "hello caf\nsecond_");
	}

	#[test]
	fn vim_normal_motions_operators_yank_paste_and_undo_redo_work() {
		let mut c = Composer::default();
		c.insert_paste("alpha beta gamma\nsecond line");

		assert_eq!(
			c.handle_key(key(KeyCode::Esc, KeyModifiers::NONE)),
			ComposerAction::None
		);
		assert_eq!(c.mode(), VimMode::Normal);

		type_keys(&mut c, "ggdw");
		assert_eq!(c.text, "beta gamma\nsecond line");

		type_keys(&mut c, "cwBETA");
		c.handle_key(key(KeyCode::Esc, KeyModifiers::NONE));
		assert_eq!(c.text, "BETA gamma\nsecond line");

		type_keys(&mut c, "u");
		assert_eq!(c.text, "beta gamma\nsecond line");
		c.handle_key(key(KeyCode::Char('r'), KeyModifiers::CONTROL));
		assert_eq!(c.text, "BETA gamma\nsecond line");

		type_keys(&mut c, "yyp");
		assert_eq!(c.text, "BETA gamma\nBETA gamma\nsecond line");

		type_keys(&mut c, "gg2dd");
		assert_eq!(c.text, "second line");

		type_keys(&mut c, "0flrL");
		assert_eq!(c.text, "second Line");
	}

	#[test]
	fn vim_ex_command_mode_runs_commands_without_losing_draft() {
		let mut c = Composer::default();
		c.insert_paste("unsent multiline\nprompt draft");
		c.handle_key(key(KeyCode::Esc, KeyModifiers::NONE));

		type_keys(&mut c, ":tools");
		assert_eq!(c.mode(), VimMode::Command);
		let action = c.handle_key(key(KeyCode::Enter, KeyModifiers::NONE));
		assert_eq!(action, ComposerAction::Command("/tools".to_string()));
		assert_eq!(c.text, "unsent multiline\nprompt draft");
		assert_eq!(c.mode(), VimMode::Normal);
	}

	#[test]
	fn vim_tab_commands_take_abbreviations_and_counts() {
		let command = |raw: &str| ComposerAction::Command(raw.to_string());
		let ex = |line: &str| {
			let mut c = Composer::default();
			c.handle_key(key(KeyCode::Esc, KeyModifiers::NONE));
			type_keys(&mut c, &format!(":{line}"));
			c.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
		};
		assert_eq!(ex("tabe research"), command("/tabnew research"));
		assert_eq!(ex("tabn"), command("/tabnext"));
		assert_eq!(ex("tabnext 2"), command("/tabnext 2"));
		assert_eq!(ex("tabN"), command("/tabprev"));
		assert_eq!(ex("tabp 2"), command("/tabprev 2"));
		assert_eq!(ex("tabl"), command("/tablast"));
		assert_eq!(ex("tabr"), command("/tabfirst"));
		assert_eq!(ex("tabc 3"), command("/tabclose 3"));

		// `2gt` is the second tab and `2gT` two tabs back, as in vim.
		let normal = |keys: &str| {
			let mut c = Composer::default();
			c.handle_key(key(KeyCode::Esc, KeyModifiers::NONE));
			let (count, chord) = keys.split_at(keys.len() - 1);
			type_keys(&mut c, count);
			c.handle_key(key(
				KeyCode::Char(chord.chars().next().unwrap()),
				KeyModifiers::NONE,
			))
		};
		assert_eq!(normal("gt"), command("/tabnext"));
		assert_eq!(normal("gT"), command("/tabprev"));
		assert_eq!(normal("2gt"), command("/tabnext 2"));
		assert_eq!(normal("3gT"), command("/tabprev 3"));
	}

	#[test]
	fn history_stashes_and_restores_unsent_draft() {
		let mut c = Composer::default();
		c.insert_paste("first prompt");
		assert_eq!(
			c.handle_key(key(KeyCode::Enter, KeyModifiers::NONE)),
			ComposerAction::Submit("first prompt".to_string())
		);

		c.insert_paste("work in progress");
		c.handle_key(key(KeyCode::Up, KeyModifiers::NONE));
		assert_eq!(c.text, "first prompt");

		c.handle_key(key(KeyCode::Down, KeyModifiers::NONE));
		assert_eq!(c.text, "work in progress");
	}
}
