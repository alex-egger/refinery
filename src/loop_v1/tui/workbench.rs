//! TUI workbench vertical slice: pure tab/session model, command palette, chrome builders,
//! and bounded per-session transcript buffers.
//!
//! Nothing in this module touches the terminal: all state transitions and line builders are
//! pure functions of their inputs so they can be unit-tested without an inline viewport.

use std::{
	collections::HashMap,
	time::{Duration, Instant},
};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{
	buffer::Cell,
	style::{Modifier, Style},
	text::{Line, Span},
};

use crate::loop_v1::tools::approval::{ApprovalDecision, ApprovalRequest};

use super::state::StatusSnapshot;
use super::theme::{BRAND_CYAN, DRAWER_BORDER, TEXT_DIM, TEXT_MUTED};

mod command;
mod transcript;

pub use command::{PaletteCommand, WorkbenchAction, palette_commands};
pub use transcript::TranscriptBuffer;

/// Stable tab/session identity. Session 1 is the always-present main tab.
pub type SessionId = u64;

pub const DEFAULT_SESSION_ID: SessionId = 1;
pub const MAX_TABS: usize = 16;
pub const TRANSCRIPT_CAP: usize = 512;

/// Maximum stored characters in a tab title (display width is further clipped by chrome).
pub const TITLE_MAX_CHARS: usize = 24;

/// How long a key has to stand on its own to answer a call that is waiting. A prompt can come
/// up in the middle of a typed sentence, and its next letter must not read as an answer.
const ANSWER_GAP: Duration = Duration::from_millis(400);

/// Workbench command-wire protocol. The unmodifiable host loop matches `ComposerAction`
/// exhaustively, so new keys are emitted as `ComposerAction::Command` values with these verbs.
pub const CMD_PALETTE: &str = "/palette";
pub const CMD_OPS: &str = "/ops";
pub const CMD_TAB_NEW: &str = "/tabnew";
pub const CMD_TAB_NEXT: &str = "/tabnext";
pub const CMD_TAB_PREV: &str = "/tabprev";
pub const CMD_TAB_FIRST: &str = "/tabfirst";
pub const CMD_TAB_LAST: &str = "/tablast";
pub const CMD_TAB_CLOSE: &str = "/tabclose";
pub const CMD_TABS: &str = "/tabs";

/// A single workbench tab. Flags are maintained by the host as session state changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tab {
	pub id: SessionId,
	pub title: String,
	pub running: bool,
	pub queued: usize,
	pub unread: usize,
	pub has_draft: bool,
	/// Named by the user when it was made or since. Until then its first prompt names it.
	titled: bool,
}

/// Compact description of the tab strip, shown only when more than one tab is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TabSummary {
	/// One-based position of the active tab.
	pub index: usize,
	pub total: usize,
	/// Another tab is running a turn or has queued prompts.
	pub activity_elsewhere: bool,
}

impl Tab {
	pub fn new(id: SessionId, title: impl Into<String>) -> Self {
		Self {
			id,
			title: title.into(),
			running: false,
			queued: 0,
			unread: 0,
			has_draft: false,
			titled: false,
		}
	}
}

/// A tab's name from the first prompt typed into it: its first line, whole words, no longer than
/// [`TITLE_MAX_CHARS`], with an ellipsis where it was cut. A `$` command names it by the command.
fn title_from_prompt(prompt: &str) -> String {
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

/// Palette overlay state: case-insensitive substring filter, selection, and input cursor.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PaletteState {
	pub open: bool,
	pub query: String,
	pub query_cursor: usize,
	pub selection: usize,
}

impl PaletteState {
	pub fn open(&mut self) {
		self.open = true;
		self.query.clear();
		self.query_cursor = 0;
		self.selection = 0;
	}

	pub fn close(&mut self) {
		self.open = false;
		self.query.clear();
		self.query_cursor = 0;
		self.selection = 0;
	}

	pub fn move_up(&mut self, len: usize) {
		if len == 0 {
			self.selection = 0;
		} else if self.selection == 0 {
			self.selection = len - 1;
		} else {
			self.selection -= 1;
		}
	}

	pub fn move_down(&mut self, len: usize) {
		if len == 0 {
			self.selection = 0;
		} else {
			self.selection = (self.selection + 1) % len;
		}
	}

	pub fn matches(&self) -> Vec<PaletteCommand> {
		let needle = self.query.to_ascii_lowercase();
		palette_commands()
			.into_iter()
			.filter(|cmd| {
				needle.is_empty()
					|| cmd.label.to_ascii_lowercase().contains(&needle)
					|| cmd.command.to_ascii_lowercase().contains(&needle)
					|| cmd.hint.to_ascii_lowercase().contains(&needle)
			})
			.collect()
	}

	pub fn selected(&self) -> Option<PaletteCommand> {
		let matches = self.matches();
		matches
			.get(self.selection.min(matches.len().saturating_sub(1)))
			.cloned()
	}
}

/// How a key press was handled by the workbench pre-route.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyRoute {
	/// Caller should pass the key to `Composer::handle_key`.
	Ignored,
	/// Palette consumed the key; caller should skip `Composer` but has no action to run.
	Consumed,
	/// Caller should execute the action (and skip `Composer`).
	Action(WorkbenchAction),
}

/// Pure workbench state: tabs, palette, ops drawer flag, and per-session transcripts.
#[derive(Debug)]
pub struct Workbench {
	tabs: Vec<Tab>,
	active_idx: usize,
	next_id: SessionId,
	palette: PaletteState,
	ops_open: bool,
	output_session: SessionId,
	transcripts: HashMap<SessionId, TranscriptBuffer>,
	/// Tool calls and shell commands waiting for the user, oldest first.
	approvals: Vec<ApprovalRequest>,
	/// When the last key arrived.
	last_key_at: Option<Instant>,
	/// How long a key must stand on its own to answer: [`ANSWER_GAP`]. Tests shorten it.
	answer_gap: Duration,
}

impl Default for Workbench {
	fn default() -> Self {
		Self::new()
	}
}

impl Workbench {
	pub fn new() -> Self {
		let mut transcripts = HashMap::new();
		transcripts.insert(DEFAULT_SESSION_ID, TranscriptBuffer::default());
		Self {
			tabs: vec![Tab::new(DEFAULT_SESSION_ID, "main")],
			active_idx: 0,
			next_id: DEFAULT_SESSION_ID + 1,
			palette: PaletteState::default(),
			ops_open: false,
			output_session: DEFAULT_SESSION_ID,
			transcripts,
			approvals: Vec::new(),
			last_key_at: None,
			answer_gap: ANSWER_GAP,
		}
	}

	/// A tool call is waiting for the user. It belongs to its own tab.
	pub fn push_approval(&mut self, request: ApprovalRequest) {
		self.resolve_approval(request.session_id, request.id);
		self.approvals.push(request);
	}

	pub fn resolve_approval(&mut self, session_id: SessionId, request_id: u64) {
		self.approvals
			.retain(|request| !(request.session_id == session_id && request.id == request_id));
	}

	/// Take the broker's word for what is still pending, after an event went missing.
	pub fn sync_approvals(&mut self, pending: Vec<ApprovalRequest>) {
		self.approvals = pending;
	}

	/// The call the active tab is waiting on.
	pub fn active_approval(&self) -> Option<&ApprovalRequest> {
		self.approvals
			.iter()
			.find(|request| request.session_id == self.active_id())
	}

	pub fn tabs(&self) -> &[Tab] {
		&self.tabs
	}

	pub fn active(&self) -> &Tab {
		&self.tabs[self.active_idx]
	}

	pub fn active_id(&self) -> SessionId {
		self.active().id
	}

	pub fn active_index(&self) -> usize {
		self.active_idx
	}

	pub fn palette(&self) -> &PaletteState {
		&self.palette
	}

	pub fn palette_mut(&mut self) -> &mut PaletteState {
		&mut self.palette
	}

	pub fn ops_open(&self) -> bool {
		self.ops_open
	}

	pub fn toggle_ops(&mut self) -> bool {
		self.ops_open = !self.ops_open;
		self.ops_open
	}

	/// Create a new tab at the end of the strip; refuse past [`MAX_TABS`].
	pub fn create_tab(&mut self, title: Option<String>) -> Option<SessionId> {
		if self.tabs.len() >= MAX_TABS {
			return None;
		}
		let id = self.allocate_id();
		let named = title
			.as_deref()
			.map(bounded_title)
			.filter(|t| !t.is_empty());
		let name = named.clone().unwrap_or_else(|| format!("tab-{id}"));
		let mut tab = Tab::new(id, name);
		tab.titled = named.is_some();
		self.tabs.push(tab);
		self.transcripts.insert(id, TranscriptBuffer::default());
		self.active_idx = self.tabs.len() - 1;
		self.output_session = id;
		Some(id)
	}

	fn allocate_id(&mut self) -> SessionId {
		while self.tabs.iter().any(|t| t.id == self.next_id) {
			self.next_id = self.next_id.wrapping_add(1).max(DEFAULT_SESSION_ID + 1);
		}
		let id = self.next_id;
		self.next_id = self.next_id.wrapping_add(1).max(DEFAULT_SESSION_ID + 1);
		id
	}

	pub fn switch_next(&mut self) -> SessionId {
		self.select_index((self.active_idx + 1) % self.tabs.len());
		self.active_id()
	}

	/// The `place`th tab from the start, the first being 1, for `2gt` and `:tabnext 2`. A number
	/// past the end names the last tab, as it lands on the last one in vim.
	pub fn tab_at(&self, place: usize) -> SessionId {
		self.tabs
			.get(place.saturating_sub(1))
			.or_else(|| self.tabs.last())
			.map_or(DEFAULT_SESSION_ID, |tab| tab.id)
	}

	/// The tab `count` places back, round the end, for `2gT` and `:tabprevious 2`.
	pub fn tab_back(&self, count: usize) -> SessionId {
		let len = self.tabs.len().max(1);
		self.tabs
			.get((self.active_idx + len - count.min(len)) % len)
			.or_else(|| self.tabs.first())
			.map_or(DEFAULT_SESSION_ID, |tab| tab.id)
	}

	/// Name a tab after the first prompt typed into it, unless it has a name of its own.
	pub fn title_from_prompt(&mut self, id: SessionId, prompt: &str) -> bool {
		let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id) else {
			return false;
		};
		if tab.titled {
			return false;
		}
		let title = title_from_prompt(prompt);
		if title.is_empty() {
			return false;
		}
		tab.title = title;
		tab.titled = true;
		true
	}

	pub fn switch_prev(&mut self) -> SessionId {
		let len = self.tabs.len();
		self.select_index((self.active_idx + len - 1) % len);
		self.active_id()
	}

	pub fn select(&mut self, id: SessionId) -> bool {
		let Some(idx) = self.tabs.iter().position(|t| t.id == id) else {
			return false;
		};
		self.select_index(idx);
		true
	}

	fn select_index(&mut self, idx: usize) {
		if idx >= self.tabs.len() {
			return;
		}
		self.active_idx = idx;
		self.tabs[idx].unread = 0;
		self.output_session = self.tabs[idx].id;
	}

	/// Refuse closing the last tab or a running session.
	pub fn close(&mut self, id: SessionId) -> bool {
		if self.tabs.len() <= 1 {
			return false;
		}
		let Some(idx) = self.tabs.iter().position(|t| t.id == id) else {
			return false;
		};
		if self.tabs[idx].running {
			return false;
		}
		self.tabs.remove(idx);
		self.transcripts.remove(&id);
		if self.active_idx >= idx {
			self.active_idx = self.active_idx.saturating_sub(1).min(self.tabs.len() - 1);
		}
		self.output_session = self.active_id();
		true
	}

	pub fn close_active(&mut self) -> bool {
		let id = self.active_id();
		self.close(id)
	}

	pub fn rename(&mut self, id: SessionId, title: &str) -> bool {
		let title = bounded_title(title);
		if title.is_empty() {
			return false;
		}
		let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id) else {
			return false;
		};
		tab.title = title;
		tab.titled = true;
		true
	}

	pub fn rename_active(&mut self, title: &str) -> bool {
		self.rename(self.active_id(), title)
	}

	pub fn set_running(&mut self, id: SessionId, running: bool) -> bool {
		let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id) else {
			return false;
		};
		tab.running = running;
		true
	}

	pub fn set_queued(&mut self, id: SessionId, queued: usize) -> bool {
		let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id) else {
			return false;
		};
		tab.queued = queued;
		true
	}

	pub fn set_draft(&mut self, id: SessionId, draft: bool) -> bool {
		let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id) else {
			return false;
		};
		tab.has_draft = draft;
		true
	}

	pub fn mark_unread(&mut self, id: SessionId) -> bool {
		let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id) else {
			return false;
		};
		tab.unread = tab.unread.saturating_add(1);
		true
	}

	/// Route a key before `Composer::handle_key`: palette input first, then a call waiting for
	/// an answer, then global bindings.
	pub fn route_key(&mut self, key: KeyEvent) -> KeyRoute {
		// An answer has to stand on its own: a prompt that came up in the middle of a typed
		// sentence is not answered by its next letter.
		let alone = self
			.last_key_at
			.is_none_or(|at| at.elapsed() >= self.answer_gap);
		self.last_key_at = Some(Instant::now());
		if self.palette.open {
			return self.route_palette_key(key);
		}
		let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
		if key.modifiers.contains(KeyModifiers::ALT) {
			return KeyRoute::Ignored;
		}
		// While a call waits, nothing is typed into the composer: a `y` that was meant for a
		// prompt must not run something unread, and a key that follows other keys in a hurry is
		// a letter of a sentence, not an answer. The tab keys still work.
		if let Some(request) = self.active_approval().cloned() {
			let global = matches!(
				key.code,
				KeyCode::F(2) | KeyCode::F(3) | KeyCode::Tab | KeyCode::BackTab
			) || matches!(key.code, KeyCode::Char('t') if ctrl);
			if !global {
				return match key.code {
					KeyCode::Char('y' | 'Y') if !ctrl && alone => {
						self.answer_approval(&request, ApprovalDecision::Approved)
					}
					// "Always" is an answer for a tool, never for a shell command.
					KeyCode::Char('a' | 'A') if !ctrl && alone && request.remembers() => {
						self.answer_approval(&request, ApprovalDecision::ApprovedAlways)
					}
					KeyCode::Char('n' | 'N') if !ctrl && alone => {
						self.answer_approval(&request, ApprovalDecision::Denied)
					}
					KeyCode::Esc if alone => {
						self.answer_approval(&request, ApprovalDecision::Denied)
					}
					_ => KeyRoute::Consumed,
				};
			}
		}
		match key.code {
			KeyCode::F(2) => KeyRoute::Action(WorkbenchAction::OpenPalette),
			KeyCode::F(3) => KeyRoute::Action(WorkbenchAction::ToggleOps),
			KeyCode::Char('t') if ctrl => KeyRoute::Action(WorkbenchAction::NewTab(None)),
			KeyCode::Tab if ctrl => KeyRoute::Action(WorkbenchAction::NextTab),
			KeyCode::BackTab => KeyRoute::Action(WorkbenchAction::PrevTab),
			_ => KeyRoute::Ignored,
		}
	}

	fn answer_approval(
		&mut self,
		request: &ApprovalRequest,
		decision: ApprovalDecision,
	) -> KeyRoute {
		self.resolve_approval(request.session_id, request.id);
		KeyRoute::Action(WorkbenchAction::Approval {
			session_id: request.session_id,
			request_id: request.id,
			decision,
		})
	}

	fn route_palette_key(&mut self, key: KeyEvent) -> KeyRoute {
		let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
		let match_count = self.palette.matches().len();
		match key.code {
			KeyCode::Esc => {
				self.palette.close();
				KeyRoute::Consumed
			}
			KeyCode::Up => {
				self.palette.move_up(match_count);
				KeyRoute::Consumed
			}
			KeyCode::Down => {
				self.palette.move_down(match_count);
				KeyRoute::Consumed
			}
			KeyCode::Enter => {
				let action = self.palette.selected().map(|c| c.action);
				self.palette.close();
				KeyRoute::Action(action.unwrap_or(WorkbenchAction::None))
			}
			KeyCode::Backspace => {
				if self.palette.query_cursor > 0 {
					let prev =
						prev_char_boundary(&self.palette.query, self.palette.query_cursor);
					self.palette
						.query
						.replace_range(prev..self.palette.query_cursor, "");
					self.palette.query_cursor = prev;
					self.palette.selection = 0;
				}
				KeyRoute::Consumed
			}
			KeyCode::Char(ch) if !ctrl && !ch.is_control() => {
				self.palette.query.insert(self.palette.query_cursor, ch);
				self.palette.query_cursor += ch.len_utf8();
				self.palette.selection = 0;
				KeyRoute::Consumed
			}
			_ => KeyRoute::Consumed,
		}
	}

	/// Apply a workbench action to tab state. Returns a command string the host should forward
	/// for actions that are ordinary slash commands (palette entries such as `/tasks`).
	pub fn apply_action(&mut self, action: WorkbenchAction) -> Option<String> {
		match action {
			// Answered by the host with the broker; there is nothing to apply here.
			WorkbenchAction::Approval { .. } => None,
			WorkbenchAction::None => None,
			WorkbenchAction::OpenPalette => {
				self.palette.open();
				None
			}
			WorkbenchAction::ToggleOps => {
				self.toggle_ops();
				None
			}
			WorkbenchAction::NewTab(title) => {
				self.create_tab(title);
				None
			}
			WorkbenchAction::NextTab => {
				self.switch_next();
				None
			}
			WorkbenchAction::PrevTab => {
				self.switch_prev();
				None
			}
			WorkbenchAction::SelectTab(id) => {
				self.select(id);
				None
			}
			WorkbenchAction::CloseTab(id) => {
				if let Some(id) = id {
					self.close(id);
				} else {
					self.close_active();
				}
				None
			}
			WorkbenchAction::RenameTab(title) => {
				self.rename_active(&title);
				None
			}
			WorkbenchAction::Tabs => None,
			WorkbenchAction::Command(cmd) => Some(cmd),
		}
	}

	/// `:tabnext 2`, `2gt` and `/tab next 2` go to the second tab from the start. Without a
	/// number, or with one that is not a place, the next tab.
	fn place_or_next(&self, arg: &str, otherwise: WorkbenchAction) -> WorkbenchAction {
		match arg.trim().parse::<usize>() {
			Ok(place) if place > 0 => WorkbenchAction::SelectTab(self.tab_at(place)),
			_ => otherwise,
		}
	}

	/// `:tabprevious 2` and `2gT` go two tabs back. Without a number, the previous one.
	fn back_or_prev(&self, arg: &str, otherwise: WorkbenchAction) -> WorkbenchAction {
		match arg.trim().parse::<usize>() {
			Ok(count) if count > 0 => WorkbenchAction::SelectTab(self.tab_back(count)),
			_ => otherwise,
		}
	}

	/// Interpret a workbench command (`/tabnew`, `/tabnext`, ...) and mutate tab state.
	/// Returns `true` when the command was handled here and should not reach the host dispatcher.
	pub fn handle_command(&mut self, raw: &str) -> bool {
		let raw = raw.trim();
		let (verb, rest) = match raw.split_once(char::is_whitespace) {
			Some((v, r)) => (v, r.trim()),
			None => (raw, ""),
		};
		let action = match verb {
			CMD_PALETTE => WorkbenchAction::OpenPalette,
			CMD_OPS => WorkbenchAction::ToggleOps,
			"/tab" => {
				let (sub, arg) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
				let arg = arg.trim();
				match sub {
					"new" => {
						WorkbenchAction::NewTab((!arg.is_empty()).then(|| arg.to_string()))
					}
					"next" => self.place_or_next(arg, WorkbenchAction::NextTab),
					"prev" | "previous" => self.back_or_prev(arg, WorkbenchAction::PrevTab),
					"first" => WorkbenchAction::SelectTab(self.tab_at(1)),
					"last" => WorkbenchAction::SelectTab(self.tab_at(usize::MAX)),
					"close" => WorkbenchAction::CloseTab(arg.parse::<SessionId>().ok()),
					"list" => WorkbenchAction::Tabs,
					"rename" => WorkbenchAction::RenameTab(arg.to_string()),
					"switch" | "select" => match arg.parse::<SessionId>() {
						Ok(id) => WorkbenchAction::SelectTab(id),
						Err(_) => return true,
					},
					_ => return true,
				}
			}
			CMD_TAB_NEW => {
				WorkbenchAction::NewTab((!rest.is_empty()).then(|| rest.to_string()))
			}
			CMD_TAB_NEXT => self.place_or_next(rest, WorkbenchAction::NextTab),
			CMD_TAB_PREV => self.back_or_prev(rest, WorkbenchAction::PrevTab),
			CMD_TAB_FIRST => WorkbenchAction::SelectTab(self.tab_at(1)),
			CMD_TAB_LAST => WorkbenchAction::SelectTab(self.tab_at(usize::MAX)),
			CMD_TAB_CLOSE => {
				let target = rest.parse::<SessionId>().ok();
				WorkbenchAction::CloseTab(target)
			}
			"/tabselect" => match rest.parse::<SessionId>() {
				Ok(id) => WorkbenchAction::SelectTab(id),
				Err(_) => return true,
			},
			"/tabrename" => WorkbenchAction::RenameTab(rest.to_string()),
			CMD_TABS => WorkbenchAction::Tabs,
			_ => return false,
		};
		self.apply_action(action);
		true
	}

	// -- bounded per-session transcript -------------------------------------------------

	pub fn set_output_session(&mut self, id: SessionId) {
		self.ensure_session(id);
		self.output_session = id;
	}

	pub fn output_session(&self) -> SessionId {
		self.output_session
	}

	pub fn ensure_session(&mut self, id: SessionId) {
		self.transcripts.entry(id).or_default();
	}

	pub fn remove_session(&mut self, id: SessionId) -> bool {
		self.transcripts.remove(&id).is_some()
	}

	#[cfg(test)]
	pub fn has_session(&self, id: SessionId) -> bool {
		self.transcripts.contains_key(&id)
	}

	/// Record rows under an explicitly attributed session (used for commit-time tagging).
	pub fn record_rows_for_session(&mut self, id: SessionId, rows: &[Vec<Cell>]) {
		self.ensure_session(id);
		if let Some(buf) = self.transcripts.get_mut(&id) {
			for row in rows {
				buf.push(row.clone());
			}
		}
	}

	pub fn transcript_rows(
		&self,
		id: SessionId,
		width: u16,
		max_rows: usize,
	) -> Vec<Vec<Cell>> {
		self.transcripts
			.get(&id)
			.map(|buf| buf.tail_rows(width as usize, max_rows))
			.unwrap_or_default()
	}

	/// Remove and return the oldest buffered rows of session `id`, keeping the newest `keep`.
	/// The caller writes the returned rows into the terminal's scrollback.
	pub fn take_transcript_overflow(&mut self, id: SessionId, keep: usize) -> Vec<Vec<Cell>> {
		let Some(buf) = self.transcripts.get_mut(&id) else {
			return Vec::new();
		};
		buf.split_front(buf.len().saturating_sub(keep))
	}

	/// Whether the next block committed for session `id` needs no blank row before it.
	pub fn transcript_ends_blank(&self, id: SessionId) -> bool {
		self.transcripts.get(&id).is_none_or(|buf| buf.ends_blank())
	}

	/// Remove and return every buffered row that belongs to a session other than `except`.
	/// Sessions without a window on screen must not hold rows back.
	pub fn take_transcripts_except(&mut self, except: SessionId) -> Vec<Vec<Cell>> {
		let mut out = Vec::new();
		for (id, buf) in self.transcripts.iter_mut() {
			if *id != except {
				out.append(&mut buf.split_front(usize::MAX));
			}
		}
		out
	}

	/// Where the active tab sits in the workbench. `None` while there is only one tab, because
	/// there is nothing to switch to and nothing to show.
	pub fn tab_summary(&self) -> Option<TabSummary> {
		(self.tabs.len() > 1).then(|| TabSummary {
			index: self.active_idx + 1,
			total: self.tabs.len(),
			activity_elsewhere: self
				.tabs
				.iter()
				.enumerate()
				.any(|(idx, tab)| idx != self.active_idx && (tab.running || tab.queued > 0)),
		})
	}

	/// Build ops drawer lines for the current status snapshot, each exactly `width` columns.
	pub fn ops_lines(&self, status: &StatusSnapshot<'_>, width: u16) -> Vec<Line<'static>> {
		build_ops_drawer(self, status, width)
	}

	/// Build palette overlay lines (input, filtered commands, hints), each exactly `width`.
	pub fn palette_lines(&self, width: u16) -> Vec<Line<'static>> {
		build_palette_lines(&self.palette, width)
	}
}

// -- pure chrome builders ---------------------------------------------------------------

fn prev_char_boundary(text: &str, cursor: usize) -> usize {
	let mut idx = cursor.saturating_sub(1).min(text.len());
	while idx > 0 && !text.is_char_boundary(idx) {
		idx -= 1;
	}
	idx
}

/// Tab titles are stored bounded so tab summaries remain predictable even for pathological input.
fn bounded_title(title: &str) -> String {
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
fn exact_width(spans: Vec<Span<'static>>, width: usize) -> Line<'static> {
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

fn clip_spans(spans: Vec<Span<'static>>, width: usize) -> Vec<Span<'static>> {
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

fn truncate(text: &str, max: usize) -> String {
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

/// Exact-width ops drawer using real counts from [`StatusSnapshot`]: a dim title, one
/// `label: value` row per fact, a dim rule.
pub fn build_ops_drawer(
	wb: &Workbench,
	status: &StatusSnapshot<'_>,
	width: u16,
) -> Vec<Line<'static>> {
	let w = width as usize;
	if w == 0 {
		return Vec::new();
	}
	let dim = Style::default().fg(TEXT_DIM);
	let muted = Style::default().fg(TEXT_MUTED);
	let rows = [
		(
			"ops",
			format!(
				"tab {}/{} · {} msgs · {} tools",
				wb.active_index() + 1,
				wb.tabs().len(),
				status.message_count,
				status.tool_count
			),
		),
		("shared checkout", status.workspace.to_string()),
		(
			"global budget",
			format!(
				"active session ${:.5}{} under cap · {} tok · {} verb",
				status.session_cost,
				status
					.max_session_cost_usd
					.map(|cap| format!("/${cap:.2}"))
					.unwrap_or_default(),
				status.session_tokens,
				status.verbosity.label()
			),
		),
		(
			"global swarm",
			format!(
				"{} active · {} queued · {} done subagents",
				status.active_subagents, status.queued_subagents, status.completed_subagents
			),
		),
		(
			"convoys",
			"shared durable state · /convoy list (count via host)".to_string(),
		),
	];
	let mut lines = Vec::with_capacity(rows.len() + 2);
	lines.push(exact_width(
		vec![
			Span::styled(" ops ", dim),
			Span::styled("F3 to close", Style::default().fg(DRAWER_BORDER)),
		],
		w,
	));
	for (label, value) in rows {
		lines.push(exact_width(
			vec![
				Span::styled(format!(" {label}:"), dim),
				Span::styled(format!(" {value}"), muted),
			],
			w,
		));
	}
	lines.push(exact_width(
		vec![Span::styled(" ──", Style::default().fg(DRAWER_BORDER))],
		w,
	));
	lines
}

/// Exact-width palette overlay: query, selection, and navigation hints. Plain rows on the
/// terminal's own background; the selection is marked with the accent.
pub fn build_palette_lines(palette: &PaletteState, width: u16) -> Vec<Line<'static>> {
	let w = width as usize;
	if w == 0 {
		return Vec::new();
	}
	let dim = Style::default().fg(TEXT_DIM);
	let muted = Style::default().fg(TEXT_MUTED);
	let accent = Style::default().fg(BRAND_CYAN).add_modifier(Modifier::BOLD);
	let matches = palette.matches();
	let mut lines = Vec::with_capacity(matches.len().min(8) + 2);
	lines.push(exact_width(
		vec![
			Span::styled(" › ", accent),
			Span::styled(truncate(&palette.query, w.saturating_sub(4)), muted),
			Span::styled("▏", accent),
		],
		w,
	));
	for (idx, cmd) in matches.iter().take(8).enumerate() {
		let selected = idx == palette.selection.min(matches.len().saturating_sub(1));
		let (mark, label_style, hint_style) = if selected {
			("●", accent, muted)
		} else {
			(" ", muted, dim)
		};
		lines.push(exact_width(
			vec![
				Span::styled(format!("  {mark} "), label_style),
				Span::styled(format!("{:<12}", cmd.label), label_style),
				Span::styled(cmd.hint.to_string(), hint_style),
			],
			w,
		));
	}
	if matches.is_empty() {
		lines.push(exact_width(
			vec![Span::styled("   no matching command", dim)],
			w,
		));
	}
	lines.push(exact_width(
		vec![Span::styled(" ↑/↓ select · enter run · esc close", dim)],
		w,
	));
	lines
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::loop_v1::tools::{approval::ApprovalSubject, permissions::PermissionClass};

	fn key(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
		KeyEvent::new(code, modifiers)
	}

	fn shell(session_id: SessionId, id: u64) -> ApprovalRequest {
		ApprovalRequest {
			id,
			session_id,
			since: Instant::now(),
			subject: ApprovalSubject::Shell {
				command: "cargo test".into(),
				cwd: ".".into(),
				timeout_secs: 60,
			},
		}
	}

	fn read(session_id: SessionId, id: u64) -> ApprovalRequest {
		ApprovalRequest {
			id,
			session_id,
			since: Instant::now(),
			subject: ApprovalSubject::Tool {
				name: "read_file".into(),
				class: PermissionClass::Read,
				summary: "file src/main.rs".into(),
			},
		}
	}

	fn ask(wb: &mut Workbench) {
		wb.push_approval(shell(wb.active_id(), 7));
	}

	/// These tests answer key after key with no pause between them, as a person at a screen
	/// never would.
	fn quick_answers(wb: &mut Workbench) {
		wb.answer_gap = Duration::ZERO;
	}

	#[test]
	fn a_letter_of_a_typed_sentence_is_not_an_answer() {
		let mut wb = Workbench::new();
		wb.push_approval(read(wb.active_id(), 8));
		// The prompt came up mid-word: "Walk" has an `a` in it.
		for letter in "Walk".chars() {
			assert_eq!(
				wb.route_key(key(KeyCode::Char(letter), KeyModifiers::NONE)),
				KeyRoute::Consumed
			);
		}
		assert!(
			wb.active_approval().is_some(),
			"the `a` of the sentence allowed nothing"
		);
		// An answer right behind a `y` is one key too many as well.
		assert_eq!(
			wb.route_key(key(KeyCode::Char('y'), KeyModifiers::NONE)),
			KeyRoute::Consumed
		);
		assert!(wb.active_approval().is_some());
		// Once the typing has stopped, the same key is an answer.
		wb.last_key_at = Some(Instant::now() - 2 * ANSWER_GAP);
		assert!(matches!(
			wb.route_key(key(KeyCode::Char('a'), KeyModifiers::NONE)),
			KeyRoute::Action(WorkbenchAction::Approval {
				request_id: 8,
				decision: ApprovalDecision::ApprovedAlways,
				..
			})
		));
	}

	#[test]
	fn a_waiting_shell_command_takes_y_n_and_esc() {
		let mut wb = Workbench::new();
		quick_answers(&mut wb);
		let session = wb.active_id();
		ask(&mut wb);
		assert_eq!(
			wb.route_key(key(KeyCode::Char('y'), KeyModifiers::NONE)),
			KeyRoute::Action(WorkbenchAction::Approval {
				session_id: session,
				request_id: 7,
				decision: ApprovalDecision::Approved
			})
		);
		assert!(wb.active_approval().is_none());

		ask(&mut wb);
		assert!(matches!(
			wb.route_key(key(KeyCode::Char('N'), KeyModifiers::NONE)),
			KeyRoute::Action(WorkbenchAction::Approval {
				decision: ApprovalDecision::Denied,
				..
			})
		));
		ask(&mut wb);
		assert!(matches!(
			wb.route_key(key(KeyCode::Esc, KeyModifiers::NONE)),
			KeyRoute::Action(WorkbenchAction::Approval {
				decision: ApprovalDecision::Denied,
				..
			})
		));
	}

	#[test]
	fn a_waiting_tool_call_can_be_allowed_always_a_shell_command_cannot() {
		let mut wb = Workbench::new();
		quick_answers(&mut wb);
		wb.push_approval(read(wb.active_id(), 8));
		assert!(matches!(
			wb.route_key(key(KeyCode::Char('a'), KeyModifiers::NONE)),
			KeyRoute::Action(WorkbenchAction::Approval {
				request_id: 8,
				decision: ApprovalDecision::ApprovedAlways,
				..
			})
		));

		// A held control key is not an answer, even for a tool.
		wb.push_approval(read(wb.active_id(), 9));
		assert_eq!(
			wb.route_key(key(KeyCode::Char('a'), KeyModifiers::CONTROL)),
			KeyRoute::Consumed
		);
		assert!(matches!(
			wb.route_key(key(KeyCode::Char('A'), KeyModifiers::NONE)),
			KeyRoute::Action(WorkbenchAction::Approval {
				request_id: 9,
				decision: ApprovalDecision::ApprovedAlways,
				..
			})
		));

		// A shell command is arbitrary: `a` reaches nothing and the call keeps waiting.
		ask(&mut wb);
		assert_eq!(
			wb.route_key(key(KeyCode::Char('a'), KeyModifiers::NONE)),
			KeyRoute::Consumed
		);
		assert!(wb.active_approval().is_some());
	}

	#[test]
	fn while_a_command_waits_nothing_reaches_the_composer_but_the_tabs_do() {
		let mut wb = Workbench::new();
		quick_answers(&mut wb);
		ask(&mut wb);
		for code in [
			KeyCode::Char('a'),
			KeyCode::Enter,
			KeyCode::Backspace,
			KeyCode::Up,
		] {
			assert_eq!(
				wb.route_key(key(code, KeyModifiers::NONE)),
				KeyRoute::Consumed
			);
		}
		assert!(wb.active_approval().is_some());
		// A held control key is not an answer.
		assert_eq!(
			wb.route_key(key(KeyCode::Char('y'), KeyModifiers::CONTROL)),
			KeyRoute::Consumed
		);
		assert!(matches!(
			wb.route_key(key(KeyCode::Char('t'), KeyModifiers::CONTROL)),
			KeyRoute::Action(WorkbenchAction::NewTab(None))
		));
		assert!(matches!(
			wb.route_key(key(KeyCode::BackTab, KeyModifiers::NONE)),
			KeyRoute::Action(WorkbenchAction::PrevTab)
		));
		assert!(
			wb.active_approval().is_some(),
			"the tab keys are not an answer"
		);
	}

	#[test]
	fn a_command_waits_in_its_own_tab_only() {
		let mut wb = Workbench::new();
		quick_answers(&mut wb);
		let other = wb.create_tab(Some("other".into())).unwrap();
		wb.push_approval(shell(other, 9));
		wb.select(DEFAULT_SESSION_ID);
		assert!(wb.active_approval().is_none());
		assert_eq!(
			wb.route_key(key(KeyCode::Char('y'), KeyModifiers::NONE)),
			KeyRoute::Ignored,
			"the main tab types on"
		);
		wb.select(other);
		assert_eq!(wb.active_approval().map(|request| request.id), Some(9));
		wb.resolve_approval(other, 9);
		wb.sync_approvals(vec![shell(other, 10)]);
		assert_eq!(wb.active_approval().map(|request| request.id), Some(10));
	}

	#[test]
	fn default_workbench_has_one_main_tab() {
		let wb = Workbench::new();
		assert_eq!(wb.tabs().len(), 1);
		assert_eq!(wb.active_id(), DEFAULT_SESSION_ID);
		assert_eq!(wb.active().title, "main");
		assert_eq!(wb.output_session(), DEFAULT_SESSION_ID);
		assert!(wb.has_session(DEFAULT_SESSION_ID));
	}

	#[test]
	fn tabs_create_switch_select_rename_and_refuse_unsafe_close() {
		let mut wb = Workbench::new();
		let a = wb.create_tab(Some(" agent ".to_string())).unwrap();
		assert_eq!(wb.active().title, "agent");
		let b = wb.create_tab(None).unwrap();
		assert_eq!(wb.tabs().len(), 3);
		assert_eq!(wb.switch_prev(), a);
		assert_eq!(wb.switch_next(), b);
		assert!(wb.select(DEFAULT_SESSION_ID));
		assert_eq!(wb.active_id(), DEFAULT_SESSION_ID);
		assert!(!wb.select(9999));
		assert!(wb.rename(b, "refinery"));
		assert_eq!(wb.tabs()[2].title, "refinery");
		assert!(wb.close(DEFAULT_SESSION_ID));
		assert_eq!(wb.tabs().len(), 2);
		assert!(wb.set_running(b, true));
		assert!(!wb.close(b), "running tab must refuse close");
		assert!(wb.set_running(b, false));
		assert!(wb.close(b));
		assert!(!wb.has_session(b));
	}

	#[test]
	fn tab_counts_go_to_a_place_or_back_a_way() {
		let mut wb = Workbench::new();
		let second = wb.create_tab(None).unwrap();
		let third = wb.create_tab(None).unwrap();
		assert_eq!(wb.tab_at(2), second);
		assert_eq!(
			wb.tab_at(99),
			third,
			"a count past the end lands on the last tab"
		);
		assert_eq!(wb.tab_at(0), DEFAULT_SESSION_ID);
		assert_eq!(wb.tab_back(1), second, "from the last tab, back one");
		wb.select(DEFAULT_SESSION_ID);
		assert_eq!(wb.tab_back(1), third, "round the end from the first");
		assert_eq!(wb.tab_back(2), second);
		assert_eq!(
			wb.tab_back(9),
			DEFAULT_SESSION_ID,
			"a count past the end is a whole turn"
		);

		wb.handle_command("/tabnext 2");
		assert_eq!(wb.active_id(), second);
		wb.handle_command("/tabnext 0");
		assert_eq!(wb.active_id(), third, "no place is the next tab");
		wb.handle_command("/tabprev 2");
		assert_eq!(wb.active_id(), DEFAULT_SESSION_ID);
		wb.handle_command("/tablast");
		assert_eq!(wb.active_id(), third);
		wb.handle_command("/tab first");
		assert_eq!(wb.active_id(), DEFAULT_SESSION_ID);
		wb.handle_command("/tab next 3");
		assert_eq!(wb.active_id(), third);
	}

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

	#[test]
	fn closing_last_tab_is_refused() {
		let mut wb = Workbench::new();
		assert!(!wb.close_active());
		assert_eq!(wb.tabs().len(), 1);
	}

	#[test]
	fn max_tabs_is_enforced() {
		let mut wb = Workbench::new();
		for _ in 1..MAX_TABS {
			assert!(wb.create_tab(None).is_some());
		}
		assert_eq!(wb.tabs().len(), MAX_TABS);
		assert!(wb.create_tab(None).is_none());
	}

	#[test]
	fn switching_clears_unread_and_tracks_flags() {
		let mut wb = Workbench::new();
		let id = wb.create_tab(Some("work".to_string())).unwrap();
		assert!(wb.select(DEFAULT_SESSION_ID));
		assert!(wb.mark_unread(id));
		assert!(wb.set_queued(id, 3));
		assert!(wb.set_draft(id, true));
		assert_eq!(wb.tabs()[1].unread, 1);
		assert!(wb.select(id));
		assert_eq!(wb.active().unread, 0);
		assert_eq!(wb.active().queued, 3);
		assert!(wb.active().has_draft);
	}

	#[test]
	fn palette_filters_moves_and_selects() {
		let mut wb = Workbench::new();
		assert_eq!(
			wb.route_key(key(KeyCode::F(2), KeyModifiers::NONE)),
			KeyRoute::Action(WorkbenchAction::OpenPalette)
		);
		wb.apply_action(WorkbenchAction::OpenPalette);
		assert!(wb.palette().open);
		for ch in "convoy".chars() {
			assert_eq!(
				wb.route_key(key(KeyCode::Char(ch), KeyModifiers::NONE)),
				KeyRoute::Consumed
			);
		}
		let matches = wb.palette().matches();
		assert_eq!(matches.len(), 1);
		assert_eq!(matches[0].command, "/convoy list");
		assert_eq!(
			wb.route_key(key(KeyCode::Enter, KeyModifiers::NONE)),
			KeyRoute::Action(WorkbenchAction::Command("/convoy list".to_string()))
		);
		assert!(!wb.palette().open);
	}

	#[test]
	fn palette_arrows_wrap_and_esc_closes_without_action() {
		let mut wb = Workbench::new();
		wb.palette_mut().open();
		let len = wb.palette().matches().len();
		assert_eq!(
			wb.route_key(key(KeyCode::Up, KeyModifiers::NONE)),
			KeyRoute::Consumed
		);
		assert_eq!(wb.palette().selection, len - 1);
		wb.palette_mut().move_down(len);
		assert_eq!(wb.palette().selection, 0);
		assert_eq!(
			wb.route_key(key(KeyCode::Esc, KeyModifiers::NONE)),
			KeyRoute::Consumed
		);
		assert!(!wb.palette().open);
	}

	#[test]
	fn global_keys_route_without_conflicting_with_alt() {
		let mut wb = Workbench::new();
		assert_eq!(
			wb.route_key(key(KeyCode::Char('t'), KeyModifiers::CONTROL)),
			KeyRoute::Action(WorkbenchAction::NewTab(None))
		);
		assert_eq!(
			wb.route_key(key(KeyCode::Tab, KeyModifiers::CONTROL)),
			KeyRoute::Action(WorkbenchAction::NextTab)
		);
		assert_eq!(
			wb.route_key(key(KeyCode::BackTab, KeyModifiers::SHIFT)),
			KeyRoute::Action(WorkbenchAction::PrevTab)
		);
		assert_eq!(
			wb.route_key(key(KeyCode::F(3), KeyModifiers::NONE)),
			KeyRoute::Action(WorkbenchAction::ToggleOps)
		);
		assert!(!wb.ops_open());
		wb.apply_action(WorkbenchAction::ToggleOps);
		assert!(wb.ops_open());
		assert_eq!(
			wb.route_key(key(KeyCode::Char('t'), KeyModifiers::ALT)),
			KeyRoute::Ignored
		);
	}

	#[test]
	fn command_protocol_matches_composer_keys() {
		let mut wb = Workbench::new();
		assert!(wb.handle_command("/tabnew alpha"));
		assert_eq!(wb.active().title, "alpha");
		assert!(wb.handle_command("/tabnext"));
		assert!(wb.handle_command("/tabprev"));
		assert!(wb.handle_command("/tabs"));
		assert!(!wb.handle_command("/tasks"));
	}

	#[test]
	fn exact_width_chrome_is_unicode_safe_at_narrow_and_wide_widths() {
		let mut wb = Workbench::new();
		let id = wb.create_tab(Some("café 会话".to_string())).unwrap();
		wb.set_running(id, true);
		let queued = vec!["x".to_string()];
		let status = StatusSnapshot {
			workspace: "café-checkout",
			model: "glm",
			tool_count: 6,
			message_count: 2,
			verbosity: super::super::state::Verbosity::Verbose,
			session_cost: 0.01,
			max_session_cost_usd: Some(2.0),
			session_tokens: 100,
			session_cached_tokens: 0,
			queued_prompts: 1,
			queued_items: &queued,
			active_subagents: 1,
			queued_subagents: 2,
			completed_subagents: 3,
			unverified_files: 0,
			turn: None,
		};
		for width in [10u16, 24, 80, 120] {
			for line in build_ops_drawer(&wb, &status, width) {
				assert_eq!(line.width(), width as usize);
			}
			wb.palette_mut().open();
			for line in build_palette_lines(wb.palette(), width) {
				assert_eq!(line.width(), width as usize);
			}
			wb.palette_mut().close();
		}
		// Creating a tab selects it, so the running tab is the active one: nothing elsewhere.
		assert_eq!(
			wb.tab_summary(),
			Some(TabSummary {
				index: 2,
				total: 2,
				activity_elsewhere: false
			})
		);
		wb.set_running(DEFAULT_SESSION_ID, true);
		assert!(wb.tab_summary().is_some_and(|t| t.activity_elsewhere));
		assert_eq!(Workbench::new().tab_summary(), None);
	}

	#[test]
	fn ops_drawer_uses_real_counts_and_labels() {
		let wb = Workbench::new();
		let queued = Vec::new();
		let status = StatusSnapshot {
			workspace: "shared-repo",
			model: "glm",
			tool_count: 9,
			message_count: 7,
			verbosity: super::super::state::Verbosity::Compact,
			session_cost: 0.123,
			max_session_cost_usd: None,
			session_tokens: 512,
			session_cached_tokens: 0,
			queued_prompts: 4,
			queued_items: &queued,
			active_subagents: 2,
			queued_subagents: 5,
			completed_subagents: 8,
			unverified_files: 0,
			turn: None,
		};
		let text = build_ops_drawer(&wb, &status, 100)
			.into_iter()
			.map(|l| l.to_string())
			.collect::<String>();
		assert!(text.contains("shared checkout: shared-repo"));
		assert!(text.contains("global budget"));
		assert!(text.contains("0.12300"));
		assert!(text.contains("global swarm"));
		assert!(text.contains("convoys: shared durable state"));
		assert!(text.contains("2 active"));
		assert!(text.contains("5 queued"));
		assert!(text.contains("8 done"));
	}
}
