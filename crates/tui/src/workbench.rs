//! TUI workbench vertical slice: pure tab/session model, command palette, tab picker, chrome
//! builders, and bounded per-session transcript buffers.
//!
//! Nothing in this module touches the terminal: all state transitions and line builders are
//! pure functions of their inputs so they can be unit-tested without an inline viewport.

use std::{
	collections::HashMap,
	time::{Duration, Instant},
};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{buffer::Cell, text::Line};

use refinery_tools::approval::{ApprovalDecision, ApprovalRequest};

use super::state::StatusSnapshot;

mod command;
mod lines;
mod ops;
mod palette;
mod picker;
mod transcript;

pub use command::WorkbenchAction;
pub use ops::build_ops_drawer;
pub use palette::{PaletteState, build_palette_lines};
pub use picker::{PickerState, TabFacts, build_picker_lines};
pub use transcript::TranscriptBuffer;

use lines::{bounded_title, prev_char_boundary, title_from_prompt};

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
pub const CMD_TAB_PICK: &str = "/tabpick";
pub const CMD_TAB_JUMP: &str = "/tabjump";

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
	picker: PickerState,
	/// What the host knows about each tab beyond the strip's flags.
	facts: HashMap<SessionId, TabFacts>,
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
			picker: PickerState::default(),
			facts: HashMap::new(),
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

	/// Whether a call in this tab is waiting for the user.
	pub fn is_waiting(&self, id: SessionId) -> bool {
		self.approvals
			.iter()
			.any(|request| request.session_id == id)
	}

	/// The tab whose call has waited longest, and it is not the one on screen. There is nothing
	/// to jump to when the only call waiting belongs to the tab already open.
	pub fn waiting_elsewhere(&self) -> Option<SessionId> {
		self.approvals
			.iter()
			.map(|request| request.session_id)
			.find(|id| *id != self.active_id() && self.tabs.iter().any(|tab| tab.id == *id))
	}

	/// Record what the host knows about a tab. A tab that is gone keeps nothing.
	pub fn set_facts(&mut self, id: SessionId, facts: TabFacts) -> bool {
		if !self.tabs.iter().any(|tab| tab.id == id) {
			return false;
		}
		self.facts.insert(id, facts);
		true
	}

	pub fn facts(&self, id: SessionId) -> TabFacts {
		self.facts.get(&id).copied().unwrap_or_default()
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

	pub fn picker(&self) -> &PickerState {
		&self.picker
	}

	pub fn ops_open(&self) -> bool {
		self.ops_open
	}

	pub fn toggle_ops(&mut self) -> bool {
		self.ops_open = !self.ops_open;
		self.ops_open
	}

	/// Create a new tab at the end of the strip; refuse past `MAX_TABS`.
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
		self.facts.remove(&id);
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

	/// Turns that finished in tabs not taken up since, over the whole strip. This is what a
	/// window title raised by a notice carries.
	pub fn unread_total(&self) -> usize {
		self.tabs.iter().map(|tab| tab.unread).sum()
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
		if self.picker.open {
			return self.route_picker_key(key);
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
				KeyCode::F(2)
					| KeyCode::F(3)
					| KeyCode::F(4)
					| KeyCode::F(5)
					| KeyCode::Tab
					| KeyCode::BackTab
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
			KeyCode::F(4) => KeyRoute::Action(WorkbenchAction::OpenPicker),
			KeyCode::F(5) => KeyRoute::Action(WorkbenchAction::JumpToWaiting),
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

	/// Open the picker on the tab that needs the user, or on the one on screen when none does.
	fn open_picker(&mut self) {
		self.palette.close();
		self.picker.open = true;
		let waiting = self
			.waiting_elsewhere()
			.and_then(|id| self.tabs.iter().position(|tab| tab.id == id));
		self.picker.selection = waiting.unwrap_or(self.active_idx);
	}

	/// While the picker is open it takes every key: nothing reaches the composer, and nothing
	/// answers a call that is waiting.
	fn route_picker_key(&mut self, key: KeyEvent) -> KeyRoute {
		let len = self.tabs.len();
		let selection = self.picker.selection.min(len.saturating_sub(1));
		match key.code {
			KeyCode::Esc | KeyCode::F(4) => {
				self.picker.open = false;
				KeyRoute::Consumed
			}
			KeyCode::Up => {
				self.picker.selection = if selection == 0 {
					len.saturating_sub(1)
				} else {
					selection - 1
				};
				KeyRoute::Consumed
			}
			KeyCode::Down => {
				self.picker.selection = if len == 0 { 0 } else { (selection + 1) % len };
				KeyRoute::Consumed
			}
			KeyCode::Enter => {
				let target = self.tabs.get(selection).map(|tab| tab.id);
				self.picker.open = false;
				KeyRoute::Action(
					target.map_or(WorkbenchAction::None, WorkbenchAction::SelectTab),
				)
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
				self.picker.open = false;
				self.palette.open();
				None
			}
			WorkbenchAction::OpenPicker => {
				self.open_picker();
				None
			}
			WorkbenchAction::JumpToWaiting => {
				if let Some(id) = self.waiting_elsewhere() {
					self.select(id);
				}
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
					"pick" | "picker" => WorkbenchAction::OpenPicker,
					"jump" | "wait" => WorkbenchAction::JumpToWaiting,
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
			CMD_TAB_PICK => WorkbenchAction::OpenPicker,
			CMD_TAB_JUMP => WorkbenchAction::JumpToWaiting,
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

	/// Build tab picker overlay lines, each exactly `width`.
	pub fn picker_lines(&self, width: u16) -> Vec<Line<'static>> {
		build_picker_lines(self, width)
	}
}

#[cfg(test)]
mod tests;
