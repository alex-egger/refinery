//! The seam between the agent loop and what shows the session: one [`FrontEnd`], of which the
//! inline terminal is the first implementation.
//!
//! The loop in `crates/agent` speaks to a front-end through this trait and names no screen of
//! its own. The methods are the ones the loop calls today, each delegating to the terminal's
//! own method, so a second front-end — the native window — answers the same calls. Input takes
//! the path that exists: text arrives as a paste followed by Enter through
//! [`FrontEnd::spawn_event_reader`], and an approval is answered by the key the terminal's keys
//! produce.

use std::time::Duration;

use crossterm::event::Event;
use ratatui::text::{Line, Span};
use serde_json::Value;
use tokio::sync::mpsc;

use refinery_base::Result;
use rig::message::Message;

use crate::{
	BannerFacts, BootState, Composer, FirstRun, SecretPrompt, SessionId, StatusSnapshot,
	TurnFooter, Verbosity, Workbench,
};

/// What the agent loop asks of a screen. The terminal ([`InlineTui`]) is the first
/// implementation; the methods are its own, so nothing the loop says changes meaning when it
/// is said to another front-end.
pub trait FrontEnd {
	/// Start the event reader: the front-end's keys, paste and resize, one event at a time.
	fn spawn_event_reader(&self) -> mpsc::UnboundedReceiver<Event>;

	/// Move the frame clock forward one step.
	fn step_tick(&mut self);

	/// Whether an idle frame is due.
	fn idle_frame_due(&mut self) -> bool;

	/// Context size for the deck. The estimate walks the whole history, so it runs only when
	/// the history has grown.
	fn set_context(&mut self, messages: &[Message], limit: Option<usize>);

	/// Take the front-end's new size.
	fn handle_resize(&mut self);

	/// Route committed scrollback rows into a session tab.
	fn set_output_session(&mut self, id: SessionId);

	/// Which session's transcript is being committed to.
	fn output_session(&self) -> SessionId;

	/// Make sure the session tab exists, without selecting it.
	fn ensure_output_session(&mut self, id: SessionId);

	/// Take a session tab and its transcript away, writing its last on-screen rows out first.
	fn remove_output_session(&mut self, id: SessionId) -> bool;

	/// The tabs, the palette, and what each tab is waiting on.
	fn workbench(&self) -> &Workbench;

	/// The same, for editing: keys, approvals, and tab commands.
	fn workbench_mut(&mut self) -> &mut Workbench;

	/// Ring the bell for a turn that finished in a tab that is not on screen, and raise a
	/// title that says what it is waiting for.
	fn ring_background_notice(&mut self, unread: usize) -> Result<()>;

	/// Settle the title after the unread count moved. Nothing rings here.
	fn settle_unread_title(&mut self, unread: usize) -> Result<()>;

	/// Whether a turn finishing in a tab that is not on screen may ring the bell.
	fn bell_enabled(&self) -> bool;

	/// Set the bell from the configuration. Read once, at boot.
	fn set_bell_enabled(&mut self, enabled: bool);

	/// Draw the session frame: header, transcript tail, live region, deck, input box, status
	/// line.
	fn draw(&mut self, composer: &Composer, status: &StatusSnapshot<'_>) -> Result<()>;

	/// Draw the animated splash the session boots behind.
	fn draw_boot(&mut self, boot: &BootState, elapsed: Duration) -> Result<()>;

	/// Draw the screen that asks which models to fetch, before the splash.
	fn draw_first_run(&mut self, ask: &FirstRun) -> Result<()>;

	/// Draw the prompt that takes a key without showing it, over the session.
	fn draw_secret(&mut self, ask: &SecretPrompt) -> Result<()>;

	/// Commit the welcome banner a session opens with.
	fn commit_banner(&mut self, facts: &BannerFacts<'_>) -> Result<()>;

	/// Commit a note: `· title`, then its lines under it.
	fn commit_system_note(
		&mut self,
		title: &str,
		body_lines: Vec<Line<'static>>,
	) -> Result<()>;

	/// Commit a note short enough to be its own body: the title, then `rest` on the same row.
	fn commit_note_line(&mut self, title: &str, rest: Vec<Span<'static>>) -> Result<()>;

	/// Commit an error: `×` and its first line, the rest indented under it.
	fn commit_error(&mut self, message: &str) -> Result<()>;

	/// Commit the prompt the user sent: `❯` and the text.
	fn commit_user_prompt(&mut self, prompt: &str) -> Result<()>;

	/// Commit the model's reasoning, at full verbosity only.
	fn commit_reasoning(&mut self, text: &str, verbosity: Verbosity) -> Result<()>;

	/// Commit a tool call: `● name` and, short of full verbosity, a summary of the arguments.
	fn commit_tool_call(
		&mut self,
		name: &str,
		arguments: &Value,
		verbosity: Verbosity,
	) -> Result<()>;

	/// Commit a tool result under its call: `↳`, how long it took, and the lines.
	fn commit_tool_result(
		&mut self,
		name: &str,
		is_error: bool,
		elapsed: Option<Duration>,
		body_lines: Vec<Line<'static>>,
		verbosity: Verbosity,
	) -> Result<()>;

	/// Commit the assistant's answer as Markdown.
	fn commit_assistant_markdown(&mut self, markdown: &str) -> Result<()>;

	/// Commit the one dim line that closes a turn: how long it took, and what it cost.
	fn commit_turn_footer(&mut self, footer: TurnFooter<'_>) -> Result<()>;
}

impl FrontEnd for crate::InlineTui {
	fn spawn_event_reader(&self) -> mpsc::UnboundedReceiver<Event> {
		crate::InlineTui::spawn_event_reader(self)
	}

	fn step_tick(&mut self) {
		crate::InlineTui::step_tick(self)
	}

	fn idle_frame_due(&mut self) -> bool {
		crate::InlineTui::idle_frame_due(self)
	}

	fn set_context(&mut self, messages: &[Message], limit: Option<usize>) {
		crate::InlineTui::set_context(self, messages, limit)
	}

	fn handle_resize(&mut self) {
		crate::InlineTui::handle_resize(self)
	}

	fn set_output_session(&mut self, id: SessionId) {
		crate::InlineTui::set_output_session(self, id)
	}

	fn output_session(&self) -> SessionId {
		crate::InlineTui::output_session(self)
	}

	fn ensure_output_session(&mut self, id: SessionId) {
		crate::InlineTui::ensure_output_session(self, id)
	}

	fn remove_output_session(&mut self, id: SessionId) -> bool {
		crate::InlineTui::remove_output_session(self, id)
	}

	fn workbench(&self) -> &Workbench {
		crate::InlineTui::workbench(self)
	}

	fn workbench_mut(&mut self) -> &mut Workbench {
		crate::InlineTui::workbench_mut(self)
	}

	fn ring_background_notice(&mut self, unread: usize) -> Result<()> {
		crate::InlineTui::ring_background_notice(self, unread)
	}

	fn settle_unread_title(&mut self, unread: usize) -> Result<()> {
		crate::InlineTui::settle_unread_title(self, unread)
	}

	fn bell_enabled(&self) -> bool {
		crate::InlineTui::bell_enabled(self)
	}

	fn set_bell_enabled(&mut self, enabled: bool) {
		crate::InlineTui::set_bell_enabled(self, enabled)
	}

	fn draw(&mut self, composer: &Composer, status: &StatusSnapshot<'_>) -> Result<()> {
		crate::InlineTui::draw(self, composer, status)
	}

	fn draw_boot(&mut self, boot: &BootState, elapsed: Duration) -> Result<()> {
		crate::InlineTui::draw_boot(self, boot, elapsed)
	}

	fn draw_first_run(&mut self, ask: &FirstRun) -> Result<()> {
		crate::InlineTui::draw_first_run(self, ask)
	}

	fn draw_secret(&mut self, ask: &SecretPrompt) -> Result<()> {
		crate::InlineTui::draw_secret(self, ask)
	}

	fn commit_banner(&mut self, facts: &BannerFacts<'_>) -> Result<()> {
		crate::InlineTui::commit_banner(self, facts)
	}

	fn commit_system_note(
		&mut self,
		title: &str,
		body_lines: Vec<Line<'static>>,
	) -> Result<()> {
		crate::InlineTui::commit_system_note(self, title, body_lines)
	}

	fn commit_note_line(&mut self, title: &str, rest: Vec<Span<'static>>) -> Result<()> {
		crate::InlineTui::commit_note_line(self, title, rest)
	}

	fn commit_error(&mut self, message: &str) -> Result<()> {
		crate::InlineTui::commit_error(self, message)
	}

	fn commit_user_prompt(&mut self, prompt: &str) -> Result<()> {
		crate::InlineTui::commit_user_prompt(self, prompt)
	}

	fn commit_reasoning(&mut self, text: &str, verbosity: Verbosity) -> Result<()> {
		crate::InlineTui::commit_reasoning(self, text, verbosity)
	}

	fn commit_tool_call(
		&mut self,
		name: &str,
		arguments: &Value,
		verbosity: Verbosity,
	) -> Result<()> {
		crate::InlineTui::commit_tool_call(self, name, arguments, verbosity)
	}

	fn commit_tool_result(
		&mut self,
		name: &str,
		is_error: bool,
		elapsed: Option<Duration>,
		body_lines: Vec<Line<'static>>,
		verbosity: Verbosity,
	) -> Result<()> {
		crate::InlineTui::commit_tool_result(
			self, name, is_error, elapsed, body_lines, verbosity,
		)
	}

	fn commit_assistant_markdown(&mut self, markdown: &str) -> Result<()> {
		crate::InlineTui::commit_assistant_markdown(self, markdown)
	}

	fn commit_turn_footer(&mut self, footer: TurnFooter<'_>) -> Result<()> {
		crate::InlineTui::commit_turn_footer(self, footer)
	}
}
