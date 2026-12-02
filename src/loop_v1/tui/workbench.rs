//! TUI workbench vertical slice: pure tab/session model, command palette, chrome builders,
//! and bounded per-session transcript buffers.
//!
//! Nothing in this module touches the terminal: all state transitions and line builders are
//! pure functions of their inputs so they can be unit-tested without an inline viewport.

use std::collections::HashMap;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{
	buffer::Cell,
	style::{Color, Modifier, Style},
	text::{Line, Span},
};

use super::state::StatusSnapshot;
use super::theme::{
	ACCENT_OK, ACCENT_WARN, BADGE_FG_DARK, BRAND_CYAN, BRAND_INDIGO, DRAWER_BORDER,
	SURFACE_BAR_BG, SURFACE_PILL_BG, TEXT_BODY, TEXT_BRIGHT, TEXT_DIM, TEXT_MUTED,
};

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

/// Workbench command-wire protocol. The unmodifiable host loop matches `ComposerAction`
/// exhaustively, so new keys are emitted as `ComposerAction::Command` values with these verbs.
pub const CMD_PALETTE: &str = "/palette";
pub const CMD_OPS: &str = "/ops";
pub const CMD_TAB_NEW: &str = "/tabnew";
pub const CMD_TAB_NEXT: &str = "/tabnext";
pub const CMD_TAB_PREV: &str = "/tabprev";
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
		}
	}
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
		}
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
		let name = title
			.as_deref()
			.map(bounded_title)
			.filter(|t| !t.is_empty())
			.unwrap_or_else(|| format!("tab-{id}"));
		self.tabs.push(Tab::new(id, name));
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
		tab.title = title.to_string();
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

	/// Route a key before `Composer::handle_key`: palette input first, then global bindings.
	pub fn route_key(&mut self, key: KeyEvent) -> KeyRoute {
		if self.palette.open {
			return self.route_palette_key(key);
		}
		let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
		if key.modifiers.contains(KeyModifiers::ALT) {
			return KeyRoute::Ignored;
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
					"next" => WorkbenchAction::NextTab,
					"prev" | "previous" => WorkbenchAction::PrevTab,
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
			CMD_TAB_NEXT => WorkbenchAction::NextTab,
			CMD_TAB_PREV => WorkbenchAction::PrevTab,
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

	/// Build a single-line tab strip of exactly `width` display columns.
	pub fn tabline(&self, width: u16) -> Line<'static> {
		build_tabline(self, width)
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

/// Tab titles are stored bounded so tablines remain predictable even for pathological input.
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

fn exact_width(spans: Vec<Span<'static>>, width: usize, bg: Color) -> Line<'static> {
	let mut used: usize = spans.iter().map(Span::width).sum();
	let mut out = spans;
	if used > width {
		out = clip_spans(out, width, bg);
		used = out.iter().map(Span::width).sum();
	}
	if used < width {
		out.push(Span::styled(
			" ".repeat(width - used),
			Style::default().bg(bg),
		));
	}
	Line::from(out)
}

fn clip_spans(spans: Vec<Span<'static>>, width: usize, bg: Color) -> Vec<Span<'static>> {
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
		out.push(Span::styled(
			" ".repeat(width - used),
			Style::default().bg(bg),
		));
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

/// Exact-width tabline: numbered tabs with status flags, a `+` hint and shared-checkout label.
pub fn build_tabline(wb: &Workbench, width: u16) -> Line<'static> {
	let bg = SURFACE_BAR_BG;
	let w = width as usize;
	if w == 0 {
		return Line::default();
	}
	let mut tabs: Vec<(usize, String, Style)> = Vec::new();
	for (idx, tab) in wb.tabs().iter().enumerate() {
		let active = idx == wb.active_index();
		let style = Style::default()
			.fg(if active { BADGE_FG_DARK } else { TEXT_BODY })
			.bg(if active { BRAND_CYAN } else { bg })
			.add_modifier(if active {
				Modifier::BOLD
			} else {
				Modifier::empty()
			});
		let mut label = format!(" {}·{}", idx + 1, truncate(&tab.title, 20));
		if tab.running {
			label.push_str(" ▶");
		}
		if tab.queued > 0 {
			label.push_str(&format!(" Q{}", tab.queued));
		}
		if tab.unread > 0 {
			label.push_str(&format!(" ●{}", tab.unread));
		}
		if tab.has_draft {
			label.push_str(" ✎");
		}
		label.push(' ');
		tabs.push((idx, label, style));
	}
	let total: usize = tabs
		.iter()
		.map(|(_, label, _)| Span::raw(label.as_str()).width())
		.sum();
	// When the strip overflows, show an active-first window so the selected tab is never clipped.
	let selected: Vec<(usize, String, Style)> = if total <= w {
		tabs
	} else {
		let active = wb.active_index();
		let mut used = 0usize;
		let mut out = Vec::new();
		for offset in 0..tabs.len() {
			let (idx, label, style) = &tabs[(active + offset) % tabs.len()];
			let max = w.saturating_sub(used);
			if max == 0 {
				break;
			}
			let text = truncate(label, max);
			if text.is_empty() {
				break;
			}
			used += Span::raw(text.as_str()).width();
			out.push((*idx, text, *style));
		}
		out
	};
	let mut spans: Vec<Span<'static>> = selected
		.into_iter()
		.map(|(_, text, style)| Span::styled(text, style))
		.collect();
	let shared = "+ new · shared checkout";
	let spare = w.saturating_sub(spans.iter().map(Span::width).sum());
	let hints = if spare >= Span::raw(shared).width() + 2 {
		format!("  {}", truncate(shared, w))
	} else if spare >= 8 {
		"  + new ".to_string()
	} else if spare >= 2 {
		" +".to_string()
	} else {
		String::new()
	};
	if !hints.is_empty() {
		spans.push(Span::styled(hints, Style::default().fg(TEXT_MUTED).bg(bg)));
	}
	exact_width(spans, w, bg)
}

/// Exact-width ops drawer using real counts from [`StatusSnapshot`].
pub fn build_ops_drawer(
	wb: &Workbench,
	status: &StatusSnapshot<'_>,
	width: u16,
) -> Vec<Line<'static>> {
	let w = width as usize;
	if w == 0 {
		return Vec::new();
	}
	let bg = SURFACE_BAR_BG;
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
		vec![Span::styled(
			" ── ops (F3) ",
			Style::default()
				.fg(BADGE_FG_DARK)
				.bg(BRAND_INDIGO)
				.add_modifier(Modifier::BOLD),
		)],
		w,
		bg,
	));
	for (label, value) in rows {
		let text = truncate(&format!(" {label}: {value} "), w);
		lines.push(exact_width(
			vec![Span::styled(text, Style::default().fg(TEXT_BRIGHT).bg(bg))],
			w,
			bg,
		));
	}
	lines.push(exact_width(
		vec![Span::styled(
			" ── ",
			Style::default().fg(DRAWER_BORDER).bg(bg),
		)],
		w,
		bg,
	));
	lines
}

/// Exact-width palette overlay: query, selection, and navigation hints.
pub fn build_palette_lines(palette: &PaletteState, width: u16) -> Vec<Line<'static>> {
	let w = width as usize;
	if w == 0 {
		return Vec::new();
	}
	let bg = SURFACE_BAR_BG;
	let matches = palette.matches();
	let mut lines = Vec::with_capacity(matches.len().min(8) + 2);
	let query = format!(" > {}▏", palette.query);
	lines.push(exact_width(
		vec![Span::styled(
			truncate(&query, w),
			Style::default()
				.fg(BRAND_CYAN)
				.bg(bg)
				.add_modifier(Modifier::BOLD),
		)],
		w,
		bg,
	));
	for (idx, cmd) in matches.iter().take(8).enumerate() {
		let selected = idx == palette.selection.min(matches.len().saturating_sub(1));
		let text = truncate(
			&format!(
				" {} {:<18} {}",
				if selected { "›" } else { " " },
				cmd.label,
				cmd.hint
			),
			w,
		);
		lines.push(exact_width(
			vec![Span::styled(
				text,
				Style::default()
					.fg(if selected { ACCENT_OK } else { TEXT_DIM })
					.bg(if selected { SURFACE_PILL_BG } else { bg })
					.add_modifier(if selected {
						Modifier::BOLD
					} else {
						Modifier::empty()
					}),
			)],
			w,
			bg,
		));
	}
	if matches.is_empty() {
		lines.push(exact_width(
			vec![Span::styled(
				" no matching command ",
				Style::default().fg(ACCENT_WARN).bg(bg),
			)],
			w,
			bg,
		));
	}
	lines.push(exact_width(
		vec![Span::styled(
			" ↑/↓ select · Enter run · Esc close ",
			Style::default().fg(TEXT_MUTED).bg(bg),
		)],
		w,
		bg,
	));
	lines
}

pub fn footer_hint_spans(width: u16, streaming: bool) -> Vec<Span<'static>> {
	if width < 3 {
		return Vec::new();
	}
	let bg = SURFACE_BAR_BG;
	let mut out = Vec::new();
	let mut used = if width < 50 { 1usize } else { 0 };
	if width >= 50 {
		out.push(Span::styled(" ", Style::default().bg(bg)));
	}
	let mut hints = if streaming {
		vec!["esc cancel"]
	} else {
		vec!["enter submit", "esc clear"]
	};
	hints.extend(["^T new", "gt/gT tabs", "F2 palette", "F3 ops"]);
	for hint in hints {
		let w = hint.len();
		if used + w + 1 > width as usize {
			break;
		}
		out.push(Span::styled(
			hint.to_string(),
			Style::default().fg(TEXT_MUTED).bg(bg),
		));
		used += w + 1;
	}
	out
}

#[cfg(test)]
mod tests {
	use super::*;

	fn key(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
		KeyEvent::new(code, modifiers)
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
		wb.set_queued(id, 2);
		wb.mark_unread(id);
		wb.set_draft(id, true);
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
			assert_eq!(build_tabline(&wb, width).width(), width as usize);
			for line in build_ops_drawer(&wb, &status, width) {
				assert_eq!(line.width(), width as usize);
			}
			wb.palette_mut().open();
			for line in build_palette_lines(wb.palette(), width) {
				assert_eq!(line.width(), width as usize);
			}
			wb.palette_mut().close();
		}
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

	#[test]
	fn footer_hints_shrink_with_width_and_preserve_stream_controls() {
		let wide = footer_hint_spans(120, false).len();
		let narrow = footer_hint_spans(30, false).len();
		assert!(wide > narrow);
		assert!(narrow <= 4);
		assert_eq!(footer_hint_spans(2, false).len(), 0);
		assert!(
			footer_hint_spans(120, true)
				.iter()
				.any(|span| span.content.as_ref() == "esc cancel")
		);
	}
}
