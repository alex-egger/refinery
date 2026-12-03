//! Inline Ratatui terminal user interface (`InlineTui`).
//!
//! The screen is a scrolling transcript with the input box pinned under it:
//!
//! ```text
//! ┌ transcript tail (the newest buffered rows; older rows live in the terminal's scrollback)
//! │ live region (streaming text, tool activity, palette — only while something is happening)
//! │ input box
//! └ status line
//! ```
//!
//! Submodules:
//! - [`boot`]: Startup splash (`BootState`) and the welcome card that outlives it.
//! - [`chrome`]: Input box borders, queued-prompt rows, and the status line.
//! - [`composer`]: Modal Vim + Readline multiline prompt editor.
//! - [`render`]: Live region previews, Markdown conversion, and JSON/tool syntax highlighting.
//! - [`scrollback`]: Transcript formatters (`commit_*`).
//! - [`state`]: Shared UI snapshots, verbosity modes, and spinner/duration helpers.
//! - [`theme`]: One-accent palette, progress bars, and the Markdown style sheet.
//! - [`workbench`]: Tabs, the command palette, the ops drawer, and per-tab transcript buffers.

mod boot;
mod chrome;
mod composer;
mod render;
mod scrollback;
mod state;
pub(crate) mod theme;
mod workbench;

pub(crate) use boot::BootState;
pub(crate) use composer::{Composer, ComposerAction, VimMode};
pub(crate) use render::format_tool_result_lines;
pub(crate) use state::{
	ActiveTool, LivePart, StatusSnapshot, TurnUiState, Verbosity, format_duration,
};
pub(crate) use workbench::{KeyRoute, SessionId, Workbench};

use std::{
	io::{self, Stdout, Write},
	sync::Once,
	thread,
	time::Duration,
};

use crossterm::{
	cursor::SetCursorStyle,
	event::{self, DisableBracketedPaste, EnableBracketedPaste, Event},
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
	build_composer_bottom_border, build_composer_top_border, build_queued_prompt_lines,
	build_status_line, composer_border_color, frame_composer_line,
};
use render::{build_live_preview_rows, render_plain_lines_to_rows};

const DEFAULT_VIEWPORT_HEIGHT: u16 = 18;
const INSERT_CHUNK_MAX_ROWS: u16 = 8;
/// Input box rows the composer may grow to before it scrolls its own text.
const MAX_COMPOSER_ROWS: u16 = 6;
/// Transcript rows the live region may never take away.
const MIN_TAIL_ROWS: u16 = 3;
/// Rows the input box and status line always occupy: two borders, one text row, one status row.
const CHROME_ROWS: u16 = 4;

static PANIC_HOOK_ONCE: Once = Once::new();

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct WorkbenchGeometry {
	framed: bool,
	comp_h: u16,
	comp_scroll_y: u16,
	live_h: u16,
	tail_h: u16,
}

/// Pure geometry for one frame, bottom-anchored: the status line takes the last row, the input
/// box sits above it, the live region grows upward from the box, and the transcript tail gets
/// whatever is left. All arithmetic saturates at tiny sizes.
fn workbench_geometry(
	area: Rect,
	raw_comp_lines: usize,
	cursor_y: u16,
	live_lines: usize,
) -> WorkbenchGeometry {
	let framed = area.height >= 6 && area.width >= 24;
	let borders = if framed { 2u16 } else { 0 };

	let max_comp_h = area
		.height
		.saturating_sub(1 + borders + MIN_TAIL_ROWS)
		.clamp(1, MAX_COMPOSER_ROWS);
	let comp_h = u16::try_from(raw_comp_lines)
		.unwrap_or(u16::MAX)
		.clamp(1, max_comp_h);
	let comp_scroll_y = cursor_y.saturating_sub(comp_h.saturating_sub(1));

	let above = area.height.saturating_sub(1 + borders + comp_h);
	let live_h = u16::try_from(live_lines)
		.unwrap_or(u16::MAX)
		.min(above.saturating_sub(MIN_TAIL_ROWS));

	WorkbenchGeometry {
		framed,
		comp_h,
		comp_scroll_y,
		live_h,
		tail_h: above - live_h,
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
}

impl InlineTui {
	pub fn new() -> Result<Self> {
		install_panic_hook();

		let (_, term_h) = terminal_size().unwrap_or((100, 32));
		let viewport_height = term_h.saturating_sub(4).clamp(6, DEFAULT_VIEWPORT_HEIGHT);

		enable_raw_mode()?;
		let mut stdout = io::stdout();
		let _ = execute!(stdout, EnableBracketedPaste);

		let backend = CrosstermBackend::new(stdout);
		let terminal = match Terminal::with_options(
			backend,
			TerminalOptions {
				viewport: Viewport::Inline(viewport_height),
			},
		) {
			Ok(t) => t,
			Err(err) => {
				let _ = execute!(io::stdout(), DisableBracketedPaste);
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

			let geo = workbench_geometry(area, raw_comp_lines.len(), cur_y, live_rows.len());

			// 1. Transcript tail, bottom-aligned so its last row touches the live region. Every
			// row below is placed relative to `area.y`: the viewport starts wherever the cursor
			// was, which is usually near the bottom of the terminal, not at row 0.
			let tail = workbench.transcript_rows(active, area.width, usize::from(geo.tail_h));
			let tail_y = geo
				.tail_h
				.saturating_sub(u16::try_from(tail.len()).unwrap_or(u16::MAX));
			render_cell_rows(
				frame,
				Rect::new(area.x, area.y + tail_y, area.width, geo.tail_h - tail_y),
				&tail,
			);

			// 2. Live region.
			let mut y = area.y + geo.tail_h;
			let live_skip = live_rows.len().saturating_sub(usize::from(geo.live_h));
			y += render_cell_rows(
				frame,
				Rect::new(area.x, y, area.width, geo.live_h),
				&live_rows[live_skip..],
			);

			// 3. Input box.
			let b_col = composer_border_color(mode);
			if geo.framed {
				let top = build_composer_top_border(area.width, b_col);
				frame.render_widget(Paragraph::new(top), Rect::new(area.x, y, area.width, 1));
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

			// 4. Status line, always the last row.
			let status_line =
				build_status_line(composer, status, workbench.tab_summary(), area.width, tick);
			frame.render_widget(
				Paragraph::new(status_line),
				Rect::new(area.x, area.bottom() - 1, area.width, 1),
			);
		})?;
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
				DisableBracketedPaste
			);
			let _ = disable_raw_mode();
			let _ = writeln!(io::stdout());
			prev(info);
		}));
	});
}
