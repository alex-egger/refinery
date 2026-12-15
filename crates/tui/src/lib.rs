#![forbid(unsafe_code)]

//! Inline Ratatui terminal user interface (`InlineTui`).
//!
//! The screen is a scrolling transcript with the input box pinned under it:
//!
//! ```text
//! ┌ header (the factory on a rule at the top-left of the window)
//! │ transcript tail (the newest buffered rows; older rows live in the terminal's scrollback)
//! │ live region (streaming text, tool activity, palette — only while something is happening)
//! │ deck (what the agent is doing; as many rows as it has lines)
//! │ input box
//! └ status line
//! ```
//!
//! Submodules:
//! - `boot`: Startup splash (`BootState`) and the welcome card that outlives it.
//! - [`cards`]: One-word span constructors for the palette, so a card names what it is for.
//! - `chrome`: Input box borders, queued-prompt rows, and the status line.
//! - [`command_table`]: Every slash command, its id, and what completes it.
//! - `composer`: Modal Vim + Readline multiline prompt editor.
//! - `deck`: The status deck over the input box: activity, backoff, context.
//! - `draw`: The frame itself: header, transcript tail, live region, deck, input box, and status line.
//! - [`front_end`]: The seam the agent loop speaks through: `FrontEnd`, with the terminal its first implementation.
//! - `first_run`: The screen that asks what to fetch when there is no model on this machine yet.
//! - [`host`]: What the terminal shows of the work behind it, asked of the runtime that built it.
//! - `layout`: Pure geometry for one frame: the row budgets and bottom-anchored layout.
//! - `mascot`: The factory on the top rule, which reacts to the agent.
//! - [`mentions`]: The index the composer completes an `@path` from, and what makes a mention.
//! - [`render`]: Live region previews, Markdown conversion, and JSON/tool syntax highlighting.
//! - `scrollback`: Transcript formatters (`commit_*`).
//! - `state`: Shared UI snapshots, verbosity modes, and spinner/duration helpers.
//! - [`theme`]: One-accent palette, progress bars, and the Markdown style sheet.
//! - `workbench`: Tabs, the command palette, the ops drawer, and per-tab transcript buffers.

mod boot;
pub mod cards;
mod chrome;
pub mod command_table;
mod composer;
mod deck;
mod draw;
mod first_run;
mod front_end;
pub mod host;
mod layout;
mod mascot;
pub mod mentions;
pub mod render;
mod scrollback;
mod secret;
mod state;
pub mod theme;
mod workbench;

pub use boot::{BannerFacts, BootState};
pub use composer::{Composer, ComposerAction, Sources, VimMode};
pub use first_run::{FirstRun, FirstRunAnswer, Offer, SearchHit, SearchQuant};
pub use front_end::FrontEnd;
pub use render::format_tool_result_lines;
/// The message of a conversation, as [`FrontEnd::set_context`] is given the history. Re-exported
/// so a second front-end can name it without standing on the crate that defines it.
pub use rig::message::Message;
pub use scrollback::TurnFooter;
pub use secret::{SecretAnswer, SecretPrompt, api_key_prompt};
pub use state::{
	ActiveTool, LivePart, StatusSnapshot, TurnUiState, Verbosity, format_duration,
};
pub use workbench::{KeyRoute, SessionId, TabFacts, Workbench, WorkbenchAction};

use std::{
	io::{self, Stdout, Write},
	sync::Once,
	thread,
	time::{Duration, Instant},
};

use crossterm::{
	cursor::SetCursorStyle,
	event::{
		self, DisableBracketedPaste, EnableBracketedPaste, Event, KeyboardEnhancementFlags,
		PopKeyboardEnhancementFlags, PushKeyboardEnhancementFlags,
	},
	execute,
	terminal::{SetTitle, disable_raw_mode, enable_raw_mode, size as terminal_size},
};
use ratatui::{Terminal, TerminalOptions, Viewport, backend::CrosstermBackend, buffer::Cell};
use tokio::sync::mpsc;

use refinery_base::Result;

const DEFAULT_VIEWPORT_HEIGHT: u16 = 27;
const INSERT_CHUNK_MAX_ROWS: u16 = 8;

/// The window title when nothing is unread: the application's name alone. A notice raises the
/// title to carry the unread count, and this is what it goes back to.
const APP_TITLE: &str = "refinery";

/// Rows the window always gives up when idle: the header's rule, the deck's two, two borders,
/// one text row, and one status row. The header is a row taller when the tabs stand on it.
const CHROME_ROWS: u16 = 7;

/// The intro scene's place in the session: up and filling the window, fading now that the user
/// has started to type, or gone for good.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Intro {
	Up,
	Fading(Instant),
	Gone,
}
/// One frame of the animation clock: sixty a second. Everything that moves counts frames
/// rather than seconds, so a rate written in frames keeps its speed only while the frame timer
/// is set to this.
pub const FRAME: Duration = Duration::from_nanos(16_666_667);
/// How long the accent takes to cross the input box border once a turn lands.
const SWEEP: Duration = Duration::from_millis(450);
const SWEEP_CELLS: u16 = 6;

static PANIC_HOOK_ONCE: Once = Once::new();

pub struct InlineTui {
	terminal: Terminal<CrosstermBackend<Stdout>>,
	viewport_height: u16,
	tick: usize,
	cursor_mode: Option<VimMode>,
	workbench: Workbench,
	/// The session whose transcript is in the on-screen window; `None` before the first draw.
	drawn_session: Option<SessionId>,
	/// Name of the tool whose call was printed last, so a result only repeats it when it
	/// would otherwise be ambiguous.
	last_tool_name: Option<String>,
	mascot: mascot::Mascot,
	/// The intro scene, which fills the window until the user starts to type.
	intro: Intro,
	/// Context size for the deck, recomputed only when the history changes length.
	context_tokens: usize,
	context_seen: Option<usize>,
	context_limit: Option<usize>,
	/// When the last turn landed; the border sweep runs from here.
	sweep_at: Option<Instant>,
	idle_ticks: u64,
	/// Whether a turn finishing in a tab that is not on screen may ring the terminal bell. The
	/// configuration is read once at boot and is not re-read while the session runs.
	bell_enabled: bool,
}

impl InlineTui {
	pub fn new() -> Result<Self> {
		install_panic_hook();

		let (_, term_h) = terminal_size().unwrap_or((100, 32));
		let viewport_height = term_h.saturating_sub(4).clamp(6, DEFAULT_VIEWPORT_HEIGHT);

		enable_raw_mode()?;
		let mut stdout = io::stdout();
		// On a terminal that speaks the kitty keyboard protocol, keys that share a byte with
		// another (Ctrl+Tab and Tab, Shift+Enter and Enter) arrive apart from then on. One that
		// does not ignores the request.
		let _ = execute!(
			stdout,
			EnableBracketedPaste,
			PushKeyboardEnhancementFlags(KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES)
		);

		let backend = CrosstermBackend::new(stdout);
		let terminal = match Terminal::with_options(
			backend,
			TerminalOptions {
				viewport: Viewport::Inline(viewport_height),
			},
		) {
			Ok(t) => t,
			Err(err) => {
				let _ = execute!(
					io::stdout(),
					PopKeyboardEnhancementFlags,
					DisableBracketedPaste
				);
				let _ = disable_raw_mode();
				return Err(err.into());
			}
		};

		Ok(Self {
			terminal,
			viewport_height,
			tick: 0,
			cursor_mode: None,
			workbench: Workbench::new(),
			drawn_session: None,
			last_tool_name: None,
			mascot: mascot::Mascot::new(),
			intro: Intro::Up,
			context_tokens: 0,
			context_seen: None,
			context_limit: None,
			sweep_at: None,
			idle_ticks: 0,
			bell_enabled: true,
		})
	}

	pub fn spawn_event_reader(&self) -> mpsc::UnboundedReceiver<Event> {
		let (tx, rx) = mpsc::unbounded_channel();
		thread::spawn(move || {
			loop {
				match event::poll(Duration::from_millis(20)) {
					Ok(true) => match event::read() {
						Ok(ev) => {
							if tx.send(ev).is_err() {
								break;
							}
						}
						Err(_) => break,
					},
					Ok(false) => {
						if tx.is_closed() {
							break;
						}
					}
					Err(_) => break,
				}
			}
		});
		rx
	}

	pub fn step_tick(&mut self) {
		self.tick = self.tick.wrapping_add(1);
	}

	/// Whether an idle frame is due. The factory moves slowly, so one frame in six is enough; a
	/// border sweep is faster and takes them all.
	pub fn idle_frame_due(&mut self) -> bool {
		self.idle_ticks = self.idle_ticks.wrapping_add(1);
		self.sweep_at.is_some_and(|at| at.elapsed() < SWEEP)
			|| self.idle_ticks.is_multiple_of(6)
	}

	/// Context size for the deck. The estimate walks the whole history, so it runs only when
	/// the history has grown.
	pub fn set_context(&mut self, messages: &[rig::message::Message], limit: Option<usize>) {
		if self.context_seen != Some(messages.len()) {
			self.context_tokens = refinery_compaction::estimate_messages_tokens(messages);
			self.context_seen = Some(messages.len());
		}
		self.context_limit = limit;
	}

	pub fn handle_resize(&mut self) {
		let _ = self.terminal.autoresize();
	}

	/// Route committed scrollback rows into a session tab (default: main, id 1).
	pub fn set_output_session(&mut self, id: SessionId) {
		self.workbench.set_output_session(id);
	}

	pub fn output_session(&self) -> SessionId {
		self.workbench.output_session()
	}

	pub fn ensure_output_session(&mut self, id: SessionId) {
		self.workbench.ensure_session(id);
	}

	pub fn remove_output_session(&mut self, id: SessionId) -> bool {
		// Its last rows were only ever on screen, so write them out before the session is gone.
		let rest = self.workbench.take_transcript_overflow(id, 0);
		let _ = self.spill_rows(&rest);
		self.workbench.remove_session(id)
	}

	pub fn workbench(&self) -> &Workbench {
		&self.workbench
	}

	pub fn workbench_mut(&mut self) -> &mut Workbench {
		&mut self.workbench
	}

	fn term_width(&self) -> u16 {
		self.terminal
			.size()
			.map(|s| s.width)
			.or_else(|_| terminal_size().map(|(w, _)| w))
			.unwrap_or(100)
			.max(20)
	}

	/// Most rows the transcript window can hold while the input box is idle.
	fn window_capacity(&self) -> usize {
		let tabs = u16::from(self.workbench.tabs().len() > 1);
		usize::from(
			self.viewport_height
				.saturating_sub(CHROME_ROWS + tabs)
				.max(1),
		)
	}

	/// Add transcript rows for the output session. Rows that fit in that session's on-screen
	/// window wait in its buffer until the next draw; anything else is written to the terminal
	/// now, so no row is ever further than one window away from the real scrollback.
	fn commit_rows(&mut self, rows: &[Vec<Cell>]) -> Result<()> {
		if rows.is_empty() {
			return Ok(());
		}
		let session = self.workbench.output_session();
		if self.drawn_session.is_none_or(|drawn| drawn == session) {
			self.workbench.record_rows_for_session(session, rows);
			let overflow = self
				.workbench
				.take_transcript_overflow(session, self.window_capacity());
			self.spill_rows(&overflow)
		} else {
			self.spill_rows(rows)
		}
	}

	/// Write rows permanently into the terminal's scrollback, above the viewport, in safe slices.
	fn spill_rows(&mut self, rows: &[Vec<Cell>]) -> Result<()> {
		if rows.is_empty() {
			return Ok(());
		}
		let (_, term_h) = terminal_size().unwrap_or((100, 32));
		let max_chunk = INSERT_CHUNK_MAX_ROWS
			.min(self.viewport_height)
			.min(term_h.saturating_sub(2))
			.max(1) as usize;

		for chunk in rows.chunks(max_chunk) {
			let h = chunk.len() as u16;
			self.terminal.insert_before(h, |buf| {
				let area = buf.area;
				for (dy, row_cells) in chunk.iter().enumerate() {
					let y = area.y + dy as u16;
					if y >= area.bottom() {
						break;
					}
					for (dx, cell) in row_cells.iter().enumerate() {
						let x = area.x + dx as u16;
						if x >= area.right() {
							break;
						}
						buf[(x, y)] = cell.clone();
					}
				}
			})?;
		}
		Ok(())
	}

	/// The window title for `unread` turns: the application's name alone when nothing is unread,
	/// the count beside it otherwise, so a title raised by a notice says what it is waiting for.
	fn unread_title(unread: usize) -> String {
		if unread == 0 {
			APP_TITLE.to_string()
		} else {
			format!("{APP_TITLE} · {unread} unread")
		}
	}

	/// The notice for a turn that finished in a tab that is not on screen: the terminal bell,
	/// then a window title that carries the unread count. The bell is written first, so a
	/// terminal that cannot take a title still rings.
	pub fn ring_background_notice(&mut self, unread: usize) -> Result<()> {
		let mut stdout = io::stdout();
		stdout.write_all(b"\x07")?;
		stdout.flush()?;
		execute!(stdout, SetTitle(Self::unread_title(unread)))?;
		Ok(())
	}

	/// The window title after the unread count moved — a tab was taken up, or its unread mark
	/// went away with it. The count still waiting is kept in the title; with nothing left, the
	/// application's name goes back up. Nothing rings here.
	pub fn settle_unread_title(&mut self, unread: usize) -> Result<()> {
		execute!(io::stdout(), SetTitle(Self::unread_title(unread)))?;
		Ok(())
	}

	/// Whether a turn finishing in a tab that is not on screen may ring the terminal bell.
	pub fn bell_enabled(&self) -> bool {
		self.bell_enabled
	}

	/// Set [`Self::bell_enabled`] from the configuration. Read once, at boot.
	pub fn set_bell_enabled(&mut self, enabled: bool) {
		self.bell_enabled = enabled;
	}
}

impl Drop for InlineTui {
	fn drop(&mut self) {
		// Rows still waiting in a window have never reached the scrollback. Session ids start at
		// 1, so excluding 0 takes every session's rows — the exit summary is one of them.
		let rest = self.workbench.take_transcripts_except(0);
		let _ = self.spill_rows(&rest);
		let _ = self.terminal.clear();
		let _ = execute!(
			io::stdout(),
			SetCursorStyle::DefaultUserShape,
			PopKeyboardEnhancementFlags,
			DisableBracketedPaste
		);
		let _ = disable_raw_mode();
		let _ = io::stdout().flush();
	}
}

fn install_panic_hook() {
	PANIC_HOOK_ONCE.call_once(|| {
		let prev = std::panic::take_hook();
		std::panic::set_hook(Box::new(move |info| {
			let _ = execute!(
				io::stdout(),
				SetCursorStyle::DefaultUserShape,
				PopKeyboardEnhancementFlags,
				DisableBracketedPaste
			);
			let _ = disable_raw_mode();
			let _ = writeln!(io::stdout());
			prev(info);
		}));
	});
}
