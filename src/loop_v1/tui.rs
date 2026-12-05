//! Inline Ratatui terminal user interface (`InlineTui`).
//!
//! The screen is a scrolling transcript with the input box pinned under it:
//!
//! ```text
//! ┌ header (Ember on a rule at the top-left of the window)
//! │ transcript tail (the newest buffered rows; older rows live in the terminal's scrollback)
//! │ live region (streaming text, tool activity, palette — only while something is happening)
//! │ deck (what the agent is doing; as many rows as it has lines)
//! │ input box
//! └ status line
//! ```
//!
//! Submodules:
//! - [`boot`]: Startup splash (`BootState`) and the welcome card that outlives it.
//! - [`chrome`]: Input box borders, queued-prompt rows, and the status line.
//! - [`composer`]: Modal Vim + Readline multiline prompt editor.
//! - [`deck`]: The status deck over the input box: activity, backoff, context.
//! - [`mascot`]: Ember, the salamander on the top rule, who reacts to the agent.
//! - [`render`]: Live region previews, Markdown conversion, and JSON/tool syntax highlighting.
//! - [`scrollback`]: Transcript formatters (`commit_*`).
//! - [`state`]: Shared UI snapshots, verbosity modes, and spinner/duration helpers.
//! - [`theme`]: One-accent palette, progress bars, and the Markdown style sheet.
//! - [`workbench`]: Tabs, the command palette, the ops drawer, and per-tab transcript buffers.

mod boot;
mod chrome;
mod composer;
mod deck;
mod mascot;
pub(crate) mod render;
mod scrollback;
mod state;
pub(crate) mod theme;
mod workbench;

pub(crate) use boot::BootState;
pub(crate) use composer::{Composer, ComposerAction, Sources, VimMode};
pub(crate) use render::format_tool_result_lines;
pub(crate) use state::{
	ActiveTool, LivePart, StatusSnapshot, TurnUiState, Verbosity, format_duration,
};
pub(crate) use workbench::{KeyRoute, SessionId, Workbench, WorkbenchAction};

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
	terminal::{disable_raw_mode, enable_raw_mode, size as terminal_size},
};
use ratatui::{
	Terminal, TerminalOptions, Viewport,
	backend::CrosstermBackend,
	buffer::Cell,
	layout::Rect,
	text::Line,
	widgets::{Clear, Paragraph},
};
use tokio::sync::mpsc;

use crate::Result;
use chrome::{
	build_approval_lines, build_composer_bottom_border, build_composer_top_border,
	build_queued_prompt_lines, build_status_line, build_tab_line, composer_border_color,
	frame_composer_line,
};
use deck::build_deck_lines;
use render::{build_live_preview_rows, render_plain_lines_to_rows};
use theme::BRAND_CYAN;

const DEFAULT_VIEWPORT_HEIGHT: u16 = 23;
const INSERT_CHUNK_MAX_ROWS: u16 = 8;
/// Input box rows the composer may grow to before it scrolls its own text.
const MAX_COMPOSER_ROWS: u16 = 6;
/// Transcript rows the live region may never take away.
const MIN_TAIL_ROWS: u16 = 3;
/// Rows the window always gives up when idle: the header's three, the deck's two, two borders,
/// one text row, and one status row.
const CHROME_ROWS: u16 = 9;
/// How long the accent takes to cross the input box border once a turn lands.
const SWEEP: Duration = Duration::from_millis(450);
const SWEEP_CELLS: u16 = 6;

static PANIC_HOOK_ONCE: Once = Once::new();

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct WorkbenchGeometry {
	framed: bool,
	comp_h: u16,
	comp_scroll_y: u16,
	live_h: u16,
	tail_h: u16,
	/// Rows at the top of the window for Ember and her rule; zero on a terminal too small.
	header_h: u16,
	/// Rows under the live region for the deck, as many as it has lines; zero without room.
	perch_h: u16,
}

/// Pure geometry for one frame, bottom-anchored: the status line takes the last row, the input
/// box sits above it, the deck is as tall as what it has to say, the live region grows upward
/// from there, the header takes the first rows, and the transcript tail gets whatever is left.
/// All arithmetic saturates at tiny sizes.
fn workbench_geometry(
	area: Rect,
	raw_comp_lines: usize,
	cursor_y: u16,
	live_lines: usize,
	deck_lines: usize,
) -> WorkbenchGeometry {
	let framed = area.height >= 6 && area.width >= 24;
	let borders = if framed { 2u16 } else { 0 };

	// The header needs its rows, the input box, a status line, and a few transcript rows under it.
	let header_h = if area.height >= 10 && area.width >= mascot::COLS + 24 {
		mascot::ROWS
	} else {
		0
	};

	// The deck is as tall as what it has to say, as long as a few transcript rows stay.
	let deck_room = area
		.height
		.saturating_sub(header_h + 1 + borders + 1 + MIN_TAIL_ROWS);
	let perch_h = if framed {
		(deck_lines as u16).min(deck_room)
	} else {
		0
	};

	let max_comp_h = area
		.height
		.saturating_sub(1 + borders + header_h + MIN_TAIL_ROWS + perch_h)
		.clamp(1, MAX_COMPOSER_ROWS);
	let comp_h = u16::try_from(raw_comp_lines)
		.unwrap_or(u16::MAX)
		.clamp(1, max_comp_h);
	let comp_scroll_y = cursor_y.saturating_sub(comp_h.saturating_sub(1));

	let above = area
		.height
		.saturating_sub(1 + borders + comp_h + perch_h + header_h);
	let live_h = u16::try_from(live_lines)
		.unwrap_or(u16::MAX)
		.min(above.saturating_sub(MIN_TAIL_ROWS));

	WorkbenchGeometry {
		framed,
		comp_h,
		comp_scroll_y,
		live_h,
		tail_h: above - live_h,
		header_h,
		perch_h,
	}
}

fn render_cell_rows(frame: &mut ratatui::Frame, area: Rect, rows: &[Vec<Cell>]) -> u16 {
	let mut rendered = 0u16;
	let buf = frame.buffer_mut();
	// Never index outside the buffer itself, whatever `area` claims: a misplaced row should
	// clip, not panic the terminal UI out of existence.
	let bottom = area.bottom().min(buf.area.bottom());
	let right = area.right().min(buf.area.right());
	for (dy, row) in rows.iter().enumerate() {
		let y = area.y.saturating_add(u16::try_from(dy).unwrap_or(u16::MAX));
		if y >= bottom {
			break;
		}
		for (dx, cell) in row.iter().enumerate() {
			let x = area.x.saturating_add(u16::try_from(dx).unwrap_or(u16::MAX));
			if x >= right {
				break;
			}
			buf[(x, y)] = cell.clone();
		}
		rendered += 1;
	}
	rendered
}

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
	/// Context size for the deck, recomputed only when the history changes length.
	context_tokens: usize,
	context_seen: Option<usize>,
	context_limit: Option<usize>,
	/// When the last turn landed; the border sweep runs from here.
	sweep_at: Option<Instant>,
	idle_ticks: u64,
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
			context_tokens: 0,
			context_seen: None,
			context_limit: None,
			sweep_at: None,
			idle_ticks: 0,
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
		self.mascot.step();
	}

	/// Whether an idle frame is due. Ember moves slowly, so one frame in three is enough; a
	/// border sweep is faster and takes them all.
	pub fn idle_frame_due(&mut self) -> bool {
		self.idle_ticks = self.idle_ticks.wrapping_add(1);
		self.sweep_at.is_some_and(|at| at.elapsed() < SWEEP)
			|| self.idle_ticks.is_multiple_of(3)
	}

	/// Context size for the deck. The estimate walks the whole history, so it runs only when
	/// the history has grown.
	pub fn set_context(&mut self, messages: &[rig::message::Message], limit: Option<usize>) {
		if self.context_seen != Some(messages.len()) {
			self.context_tokens =
				crate::loop_v1::agent::prune::estimate_messages_tokens(messages);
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
		usize::from(self.viewport_height.saturating_sub(CHROME_ROWS).max(1))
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

	/// Back-compatible draw entry point using the inline workbench state.
	pub fn draw(&mut self, composer: &Composer, status: &StatusSnapshot<'_>) -> Result<()> {
		let mut workbench = std::mem::take(&mut self.workbench);
		let result = self.draw_workbench(composer, status, &mut workbench);
		self.workbench = workbench;
		result
	}

	pub fn draw_workbench(
		&mut self,
		composer: &Composer,
		status: &StatusSnapshot<'_>,
		workbench: &mut Workbench,
	) -> Result<()> {
		let active = workbench.active_id();

		// Rows that were only on screen for a tab that is no longer active go to the scrollback
		// now, in order, before the window shows anything else.
		if let Some(previous) = self.drawn_session.filter(|drawn| *drawn != active) {
			let rest = workbench.take_transcript_overflow(previous, 0);
			self.spill_rows(&rest)?;
		}
		let stray = workbench.take_transcripts_except(active);
		self.spill_rows(&stray)?;
		self.drawn_session = Some(active);

		let mode = composer.mode();
		if self.cursor_mode != Some(mode) {
			let shape = match mode {
				VimMode::Normal => SetCursorStyle::SteadyBlock,
				VimMode::Insert | VimMode::Command => SetCursorStyle::SteadyBar,
			};
			let _ = execute!(io::stdout(), shape);
			self.cursor_mode = Some(mode);
		}

		let tick = self.tick;
		let busy = status.turn.is_some();
		let mood = self.mascot.mood(status.turn);
		let sprite = self.mascot.frame(mood, tick);
		// The border sweep, as a position along the top border from 0 to 1.
		let sweep = self
			.sweep_at
			.map(|at| at.elapsed().as_secs_f32() / SWEEP.as_secs_f32())
			.filter(|progress| *progress < 1.0);
		let mut caret = None;
		self.terminal.draw(|frame| {
			let area = frame.area();
			frame.render_widget(Clear, area);
			if area.height == 0 || area.width < 10 {
				return;
			}

			let framed = area.height >= 6 && area.width >= 24;
			let comp_inner_w = if framed {
				area.width.saturating_sub(4)
			} else {
				area.width
			};
			let (raw_comp_lines, cur_x, cur_y) = composer.visual_lines(comp_inner_w, busy);
			caret = Some((cur_x, comp_inner_w));

			// Rows between the transcript and the input box: overlays first, then the live turn
			// and any queued prompts. Only the latest of these fit once the frame is laid out.
			let mut live_rows: Vec<Vec<Cell>> = Vec::new();
			if workbench.palette().open {
				live_rows.extend(render_plain_lines_to_rows(
					&workbench.palette_lines(area.width),
					area.width,
				));
			}
			if workbench.ops_open() {
				live_rows.extend(render_plain_lines_to_rows(
					&workbench.ops_lines(status, area.width),
					area.width,
				));
			}
			// A call waiting for the user stands in for the live region: it is what the turn is
			// doing.
			if live_rows.is_empty()
				&& let Some(request) = workbench.active_approval()
			{
				live_rows.extend(render_plain_lines_to_rows(
					&build_approval_lines(request, area.width),
					area.width,
				));
			}
			if live_rows.is_empty() {
				if let Some(turn) = status.turn {
					live_rows.extend(build_live_preview_rows(
						turn,
						area.width,
						usize::from(area.height),
						tick,
					));
				}
				if !status.queued_items.is_empty() {
					live_rows.extend(render_plain_lines_to_rows(
						&build_queued_prompt_lines(status.queued_items, area.width),
						area.width,
					));
				}
			}
			// The list `@` or `$ ` opens sits right over the input box, under whatever else is
			// going on, so it is the last thing left out when the room runs short.
			if let Some(list) = composer.completion_lines(area.width) {
				live_rows.extend(render_plain_lines_to_rows(&list, area.width));
			}

			let deck_lines = build_deck_lines(
				composer,
				status,
				workbench.active_approval(),
				self.context_tokens,
				self.context_limit,
			);
			let geo = workbench_geometry(
				area,
				raw_comp_lines.len(),
				cur_y,
				live_rows.len(),
				deck_lines.len(),
			);

			// Every row below is placed relative to `area.y`: the viewport starts wherever the
			// cursor was, which is usually near the bottom of the terminal, not at row 0.
			// 1. Header: Ember on a rule at the top-left of the window, the rule on to the edge,
			// and the tabs standing on it, the active one on a lit piece of the rule.
			let tab_line = (geo.header_h > 0)
				.then(|| {
					let room = usize::from(area.width - mascot::COLS - 1);
					build_tab_line(workbench.tabs(), workbench.active_index(), room)
				})
				.flatten();
			if geo.header_h > 0 {
				render_cell_rows(
					frame,
					Rect::new(area.x, area.y, mascot::COLS, mascot::ROWS),
					&sprite,
				);
				let rule = mascot::Mascot::rule(usize::from(area.width - mascot::COLS));
				render_cell_rows(
					frame,
					Rect::new(
						area.x + mascot::COLS,
						area.y + mascot::ROWS - 1,
						area.width - mascot::COLS,
						1,
					),
					&[rule],
				);
				if let Some(tabs) = &tab_line {
					let (x, w) = (area.x + mascot::COLS + 1, area.width - mascot::COLS - 1);
					let labels =
						render_plain_lines_to_rows(std::slice::from_ref(&tabs.labels), w)
							.into_iter()
							.next()
							.unwrap_or_default();
					render_cell_rows(
						frame,
						Rect::new(x, area.y + mascot::ROWS - 2, w, 1),
						&[labels],
					);
					render_cell_rows(
						frame,
						Rect::new(
							x + u16::try_from(tabs.lit_at).unwrap_or(u16::MAX),
							area.y + mascot::ROWS - 1,
							u16::try_from(tabs.lit.len()).unwrap_or(u16::MAX),
							1,
						),
						std::slice::from_ref(&tabs.lit),
					);
				}
			}

			// 2. Transcript tail, bottom-aligned so its last row touches the live region.
			let top = area.y + geo.header_h;
			let tail = workbench.transcript_rows(active, area.width, usize::from(geo.tail_h));
			let tail_y = geo
				.tail_h
				.saturating_sub(u16::try_from(tail.len()).unwrap_or(u16::MAX));
			render_cell_rows(
				frame,
				Rect::new(area.x, top + tail_y, area.width, geo.tail_h - tail_y),
				&tail,
			);

			// 3. Live region.
			let mut y = top + geo.tail_h;
			let live_skip = live_rows.len().saturating_sub(usize::from(geo.live_h));
			y += render_cell_rows(
				frame,
				Rect::new(area.x, y, area.width, geo.live_h),
				&live_rows[live_skip..],
			);

			// 4. Deck: as many rows as it has lines, the whole width, over the input box.
			if geo.perch_h > 0 {
				let deck_rows = render_plain_lines_to_rows(&deck_lines, area.width);
				let shown = deck_rows.len().min(usize::from(geo.perch_h));
				let skip = deck_rows.len() - shown;
				y += render_cell_rows(
					frame,
					Rect::new(area.x, y, area.width, geo.perch_h),
					&deck_rows[skip..],
				);
			}

			// 5. Input box. A turn that just landed sweeps across its top border.
			let b_col = composer_border_color(mode);
			if geo.framed {
				let top = build_composer_top_border(area.width, b_col);
				frame.render_widget(Paragraph::new(top), Rect::new(area.x, y, area.width, 1));
				if let Some(progress) = sweep {
					let travel = area.width.saturating_sub(2 + SWEEP_CELLS);
					let start = 1 + (progress * f32::from(travel)) as u16;
					for i in 0..SWEEP_CELLS {
						frame.buffer_mut()[(area.x + start + i, y)].set_fg(BRAND_CYAN);
					}
				}
				y += 1;
			}
			let comp_rect = Rect::new(area.x, y, area.width, geo.comp_h);
			let display_lines: Vec<Line<'static>> = raw_comp_lines
				.into_iter()
				.map(|line| {
					if geo.framed {
						frame_composer_line(line.spans, area.width, b_col)
					} else {
						line
					}
				})
				.collect();
			frame.render_widget(
				Paragraph::new(display_lines).scroll((geo.comp_scroll_y, 0)),
				comp_rect,
			);
			let visible_cur_y = cur_y.saturating_sub(geo.comp_scroll_y);
			if visible_cur_y < comp_rect.height {
				let x_offset = if geo.framed { cur_x + 2 } else { cur_x };
				frame.set_cursor_position((
					(comp_rect.x + x_offset).min(comp_rect.right().saturating_sub(1)),
					comp_rect.y + visible_cur_y,
				));
			}
			y += geo.comp_h;
			if geo.framed {
				let bottom = build_composer_bottom_border(area.width, b_col);
				frame.render_widget(
					Paragraph::new(bottom),
					Rect::new(area.x, y, area.width, 1),
				);
			}

			// 6. Status line, always the last row. It carries the key hints only when the terminal
			// is too small for the deck, and counts the tabs only when there is no rule to stand
			// them on.
			let status_line = build_status_line(
				composer,
				status,
				if tab_line.is_some() {
					None
				} else {
					workbench.tab_summary()
				},
				area.width,
				tick,
				geo.perch_h == 0,
			);
			frame.render_widget(
				Paragraph::new(status_line),
				Rect::new(area.x, area.bottom() - 1, area.width, 1),
			);
		})?;
		// Ember's eye follows the caret from the next frame on.
		if let Some((x, width)) = caret {
			self.mascot.watch_caret(usize::from(x), usize::from(width));
		}
		Ok(())
	}

	/// Render the animated startup card inside the inline viewport.
	pub fn draw_boot(&mut self, boot: &BootState, elapsed: Duration) -> Result<()> {
		let tick = self.tick;
		self.terminal.draw(|frame| {
			let area = frame.area();
			frame.render_widget(Clear, area);
			if area.height == 0 || area.width < 10 {
				return;
			}
			let lines = boot.render_lines(area.width, area.height, tick, elapsed);
			let h = (lines.len() as u16).min(area.height);
			frame.render_widget(
				Paragraph::new(lines),
				Rect::new(area.x, area.y, area.width, h),
			);
		})?;
		Ok(())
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
