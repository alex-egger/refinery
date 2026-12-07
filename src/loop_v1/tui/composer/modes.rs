//! Escape handling, Insert mode (Readline shortcuts), `:command` Ex mode, and buffer submission.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::{
	super::workbench::{
		CMD_OPS, CMD_PALETTE, CMD_TAB_CLOSE, CMD_TAB_FIRST, CMD_TAB_LAST, CMD_TAB_NEW,
		CMD_TAB_NEXT, CMD_TAB_PREV, CMD_TABS,
	},
	Composer, ComposerAction, VimMode,
	motions::{next_str_boundary, prev_str_boundary},
};

impl Composer {
	pub(super) fn handle_escape(&mut self) -> ComposerAction {
		match self.mode {
			VimMode::Insert => {
				self.mode = VimMode::Normal;
				self.pending.clear();
				// Step back onto the last character on the line (classic Vim Normal cursor behavior)
				let (start, _) = self.current_line_bounds();
				if self.cursor > start {
					self.cursor = self.prev_boundary(self.cursor);
				}
				self.clamp_normal_cursor();
				ComposerAction::None
			}
			VimMode::Command => {
				self.cmd_text.clear();
				self.cmd_cursor = 0;
				self.mode = VimMode::Normal;
				self.clamp_normal_cursor();
				ComposerAction::None
			}
			VimMode::Normal => {
				if self.pending.is_active() {
					self.pending.clear();
					ComposerAction::None
				} else {
					ComposerAction::CancelStream
				}
			}
		}
	}

	pub(super) fn handle_insert_key(&mut self, key: KeyEvent) -> ComposerAction {
		let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
		let alt = key.modifiers.contains(KeyModifiers::ALT);
		let shift = key.modifiers.contains(KeyModifiers::SHIFT);

		match key.code {
			KeyCode::Char('d') if ctrl => {
				if self.text.is_empty() {
					return ComposerAction::Exit;
				}
				self.push_undo();
				self.delete_forward();
			}
			KeyCode::Char('j') if ctrl => {
				self.push_undo();
				self.insert_char('\n');
			}
			KeyCode::Enter if alt || shift => {
				self.push_undo();
				self.insert_char('\n');
			}
			KeyCode::Enter => return self.submit_buffer(),
			KeyCode::Char('a') if ctrl => self.move_line_start(),
			KeyCode::Char('e') if ctrl => self.move_line_end(),
			KeyCode::Char('u') if ctrl => {
				self.push_undo();
				self.kill_line_backward();
			}
			KeyCode::Char('k') if ctrl => {
				self.push_undo();
				self.kill_line_forward();
			}
			KeyCode::Char('w') if ctrl => {
				self.push_undo();
				self.delete_word_backward();
			}
			KeyCode::Char('p') if ctrl => self.history_prev(),
			KeyCode::Char('n') if ctrl => self.history_next(),
			KeyCode::Backspace if alt => {
				self.push_undo();
				self.delete_word_backward();
			}
			KeyCode::Backspace => {
				if self.cursor > 0 {
					self.push_undo();
					self.delete_backward();
				}
			}
			KeyCode::Delete => {
				if self.cursor < self.text.len() {
					self.push_undo();
					self.delete_forward();
				}
			}
			KeyCode::Left => self.move_left(),
			KeyCode::Right => self.move_right(),
			KeyCode::Home => self.move_line_start(),
			KeyCode::End => self.move_line_end(),
			KeyCode::Up => {
				if !self.move_vertical(-1) {
					self.history_prev();
				}
			}
			KeyCode::Down => {
				if !self.move_vertical(1) {
					self.history_next();
				}
			}
			KeyCode::Tab => {
				self.push_undo();
				self.text.insert_str(self.cursor, "    ");
				self.cursor += 4;
			}
			KeyCode::Char(ch) if !ctrl => {
				if ch.is_whitespace() || self.undo_stack.is_empty() {
					self.push_undo();
				}
				self.insert_char(ch);
			}
			_ => {}
		}

		ComposerAction::None
	}

	pub(super) fn handle_command_key(&mut self, key: KeyEvent) -> ComposerAction {
		let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);

		match key.code {
			KeyCode::Enter => {
				let raw_cmd = self.cmd_text.trim().to_string();
				self.cmd_text.clear();
				self.cmd_cursor = 0;
				self.mode = VimMode::Normal;
				self.clamp_normal_cursor();
				return self.execute_ex_command(&raw_cmd);
			}
			KeyCode::Backspace => {
				if self.cmd_cursor == 0 && self.cmd_text.is_empty() {
					self.mode = VimMode::Normal;
					self.clamp_normal_cursor();
				} else if self.cmd_cursor > 0 {
					let prev = prev_str_boundary(&self.cmd_text, self.cmd_cursor);
					self.cmd_text.replace_range(prev..self.cmd_cursor, "");
					self.cmd_cursor = prev;
				}
			}
			KeyCode::Delete => {
				if self.cmd_cursor < self.cmd_text.len() {
					let next = next_str_boundary(&self.cmd_text, self.cmd_cursor);
					self.cmd_text.replace_range(self.cmd_cursor..next, "");
				}
			}
			KeyCode::Left => {
				self.cmd_cursor = prev_str_boundary(&self.cmd_text, self.cmd_cursor);
			}
			KeyCode::Right => {
				self.cmd_cursor = next_str_boundary(&self.cmd_text, self.cmd_cursor);
			}
			KeyCode::Home => self.cmd_cursor = 0,
			KeyCode::End => self.cmd_cursor = self.cmd_text.len(),
			KeyCode::Char('a') if ctrl => self.cmd_cursor = 0,
			KeyCode::Char('e') if ctrl => self.cmd_cursor = self.cmd_text.len(),
			KeyCode::Char('u') if ctrl => {
				self.cmd_text.replace_range(0..self.cmd_cursor, "");
				self.cmd_cursor = 0;
			}
			KeyCode::Char(ch) if !ctrl => {
				self.cmd_text.insert(self.cmd_cursor, ch);
				self.cmd_cursor += ch.len_utf8();
			}
			_ => {}
		}

		ComposerAction::None
	}

	fn execute_ex_command(&mut self, raw: &str) -> ComposerAction {
		if raw.is_empty() {
			return ComposerAction::None;
		}
		let mut parts = raw.splitn(2, char::is_whitespace);
		let verb = parts.next().unwrap_or("");
		let rest = parts.next().map(str::trim).unwrap_or("");

		match verb {
			"q" | "q!" | "qa" | "qa!" | "quit" | "exit" => {
				ComposerAction::Command("/q".to_string())
			}
			"w" | "send" | "submit" => self.submit_buffer(),
			"wq" | "x" => {
				if self.text.trim().is_empty() {
					ComposerAction::Command("/q".to_string())
				} else {
					self.submit_buffer()
				}
			}
			"d" | "bd" | "clearbuf" => {
				self.clear();
				ComposerAction::None
			}
			"retry" => ComposerAction::RetryNow,
			"h" | "help" | "?" => ComposerAction::Command("/help".to_string()),
			"tools" | "ls" => ComposerAction::Command("/tools".to_string()),
			"mcp" => ComposerAction::Command(if rest.is_empty() {
				"/mcp".to_string()
			} else {
				format!("/mcp {rest}")
			}),
			"v" | "verbosity" => {
				if rest.is_empty() {
					ComposerAction::Command("/v".to_string())
				} else {
					ComposerAction::Command(format!("/v {rest}"))
				}
			}
			"m" | "model" => {
				if rest.is_empty() {
					ComposerAction::Command("/model".to_string())
				} else {
					ComposerAction::Command(format!("/model {rest}"))
				}
			}
			"s" | "p" | "messages" | "history" => {
				if rest.is_empty() {
					ComposerAction::Command("/s".to_string())
				} else {
					ComposerAction::Command(format!("/s {rest}"))
				}
			}
			"prune" => {
				if rest.is_empty() {
					ComposerAction::Command("/prune".to_string())
				} else {
					ComposerAction::Command(format!("/prune {rest}"))
				}
			}
			"c" | "compact" => {
				if rest.is_empty() {
					ComposerAction::Command("/c".to_string())
				} else {
					ComposerAction::Command(format!("/c {rest}"))
				}
			}
			// Tabs, by vim's names and its abbreviations. A count goes with them: `:tabnext 2` is
			// the second tab, `:tabprevious 2` is two back, `:tabclose 3` closes that one.
			"tabnew" | "tabe" | "tabedit" => {
				ComposerAction::Command(with_rest(CMD_TAB_NEW, rest))
			}
			"tabnext" | "tabn" => ComposerAction::Command(with_rest(CMD_TAB_NEXT, rest)),
			"tabprev" | "tabp" | "tabprevious" | "tabN" | "tabNext" => {
				ComposerAction::Command(with_rest(CMD_TAB_PREV, rest))
			}
			"tabfirst" | "tabfir" | "tabrewind" | "tabr" => {
				ComposerAction::Command(CMD_TAB_FIRST.to_string())
			}
			"tablast" | "tabl" => ComposerAction::Command(CMD_TAB_LAST.to_string()),
			"tabclose" | "tabc" => ComposerAction::Command(with_rest(CMD_TAB_CLOSE, rest)),
			"tabs" => ComposerAction::Command(CMD_TABS.to_string()),
			"palette" => ComposerAction::Command(CMD_PALETTE.to_string()),
			"ops" => ComposerAction::Command(CMD_OPS.to_string()),

			"clear" | "reset" | "new" => ComposerAction::Command("/clear".to_string()),
			// Any other verb the command table names goes to its command, with what follows it.
			other => match crate::loop_v1::command_table::lookup_ex(other) {
				Some(spec) if spec.answered_by_host() => {
					ComposerAction::Command(with_rest(spec.name, rest))
				}
				_ => {
					let normalized = other.trim_start_matches('/');
					if rest.is_empty() {
						ComposerAction::Command(format!("/{normalized}"))
					} else {
						ComposerAction::Command(format!("/{normalized} {rest}"))
					}
				}
			},
		}
	}

	pub(super) fn submit_buffer(&mut self) -> ComposerAction {
		let submitted = self.text.trim().to_string();
		self.text.clear();
		self.cursor = 0;
		self.history_idx = None;
		self.draft_stash.clear();
		self.undo_stack.clear();
		self.redo_stack.clear();
		self.pending.clear();
		self.mode = VimMode::Insert;
		self.completion = None;

		// Nothing typed sends nothing, unless an image is waiting to go.
		if submitted.is_empty() && self.attachments.is_empty() {
			return ComposerAction::None;
		}
		if !submitted.is_empty() && self.history.last() != Some(&submitted) {
			self.history.push(submitted.clone());
		}
		ComposerAction::Submit(submitted)
	}
}

/// A command with what follows it on the `:` line, if anything does.
fn with_rest(command: &str, rest: &str) -> String {
	if rest.is_empty() {
		command.to_string()
	} else {
		format!("{command} {rest}")
	}
}
