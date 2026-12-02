//! Inline Ratatui terminal user interface (`InlineTui`).
//!
//! Submodules:
//! - [`boot`]: Animated startup viewport (`BootState`) and permanent welcome banner.
//! - [`chrome`]: Header bar, activity strip, framed composer borders, and Vim statusline footer.
//! - [`composer`]: Modal Vim + Readline multiline prompt editor.
//! - [`render`]: Live viewport previews, Markdown/gutter layout, and JSON/tool syntax highlighting.
//! - [`scrollback`]: Permanent scrollback commit formatters (`commit_*`).
//! - [`state`]: Shared UI snapshots, verbosity modes, and spinner/duration helpers.
//! - [`theme`]: TrueColor palette, gradients, shimmer spans, and smooth progress bars.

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
	build_activity_bar, build_composer_bottom_border, build_composer_top_border,
	build_footer_bar, build_header_bar, build_queued_prompts_drawer, composer_border_color,
	frame_composer_line,
};
use render::build_live_preview_rows;

const DEFAULT_VIEWPORT_HEIGHT: u16 = 18;
const INSERT_CHUNK_MAX_ROWS: u16 = 8;

static PANIC_HOOK_ONCE: Once = Once::new();

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct WorkbenchGeometry {
	framed: bool,
	max_comp_h: u16,
	comp_h: u16,
	comp_scroll_y: u16,
	dock_h: u16,
	overlay_budget: u16,
}

/// Pure geometry for the workbench viewport: all arithmetic is saturating at tiny sizes.
fn workbench_geometry(
	area: Rect,
	top_rows: u16,
	raw_comp_lines: usize,
	cursor_y: u16,
	overlay_lines: usize,
) -> WorkbenchGeometry {
	let framed = area.height >= 6 && area.width >= 24;
	let fixed_below = if framed { 3u16 } else { 1u16 };
	let remaining = area.height.saturating_sub(top_rows);
	let max_comp_h = remaining.saturating_sub(fixed_below).clamp(1, 6);
	let comp_scroll_y = if cursor_y >= max_comp_h {
		cursor_y - max_comp_h + 1
	} else {
		0
	};
	let comp_h = (raw_comp_lines as u16).clamp(1, max_comp_h);
	let dock_h = comp_h.saturating_add(fixed_below);
	let overlay_budget = remaining.saturating_sub(dock_h).min(overlay_lines as u16);
	WorkbenchGeometry {
		framed,
		max_comp_h,
		comp_h,
		comp_scroll_y,
		dock_h,
		overlay_budget,
	}
}

fn render_cell_rows(frame: &mut ratatui::Frame, area: Rect, rows: &[Vec<Cell>]) -> u16 {
	let mut rendered = 0u16;
	let buf = frame.buffer_mut();
	for (dy, row) in rows.iter().enumerate() {
		let y = area.y + dy as u16;
		if y >= area.bottom() {
			break;
		}
		for (dx, cell) in row.iter().enumerate() {
			let x = area.x + dx as u16;
			if x >= area.right() {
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
	pending_commits: Vec<(SessionId, Vec<Vec<Cell>>)>,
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
			pending_commits: Vec::new(),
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

	/// Commit pre-styled visual rows permanently above the inline viewport in safe slices.
	fn commit_rows(&mut self, rows: &[Vec<Cell>]) -> Result<()> {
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
		self.stage_pending_rows(rows);
		Ok(())
	}

	fn stage_pending_rows(&mut self, rows: &[Vec<Cell>]) {
		if rows.is_empty() {
			return;
		}
		let session = self.workbench.output_session();
		self.pending_commits.push((session, rows.to_vec()));
	}

	fn drain_pending_commits(&mut self, workbench: &mut Workbench) {
		if self.pending_commits.is_empty() {
			return;
		}
		let pending = std::mem::take(&mut self.pending_commits);
		for (session, rows) in pending {
			workbench.record_rows_for_session(session, &rows);
		}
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
		self.drain_pending_commits(workbench);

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

			let mut y = area.y;

			// 1. Structured header and session tabline are always rendered first.
			let hdr = build_header_bar(status, area.width, tick);
			frame.render_widget(Paragraph::new(hdr), Rect::new(area.x, y, area.width, 1));
			y += 1;
			if y >= area.bottom() {
				return;
			}
			let tabs = workbench.tabline(area.width);
			frame.render_widget(Paragraph::new(tabs), Rect::new(area.x, y, area.width, 1));
			y += 1;
			if y >= area.bottom() {
				return;
			}

			let framed = area.height >= 6 && area.width >= 24;
			let comp_inner_w = if framed {
				area.width.saturating_sub(4)
			} else {
				area.width
			};
			let (raw_comp_lines, cur_x, cur_y) = composer.visual_lines(comp_inner_w, busy);

			// Palette and ops drawers are shown whenever their state is enabled, within budget.
			let mut overlay_lines = Vec::new();
			if workbench.palette().open {
				overlay_lines.extend(workbench.palette_lines(area.width));
			}
			if workbench.ops_open() {
				overlay_lines.extend(workbench.ops_lines(status, area.width));
			}
			let geo =
				workbench_geometry(area, 2, raw_comp_lines.len(), cur_y, overlay_lines.len());
			for line in overlay_lines.iter().take(geo.overlay_budget as usize) {
				if y >= area.bottom() {
					break;
				}
				frame.render_widget(
					Paragraph::new(line.clone()),
					Rect::new(area.x, y, area.width, 1),
				);
				y += 1;
			}

			let body_bottom = area.bottom().saturating_sub(geo.dock_h);

			// 2. Live streaming preview + activity strip (when a turn is active).
			if let Some(turn) = status.turn {
				let avail = body_bottom.saturating_sub(y);
				if avail >= 2 {
					let max_live_h = (avail - 1) as usize;
					let live_rows =
						build_live_preview_rows(turn, area.width, max_live_h, tick);
					let live_h = (live_rows.len() as u16).min(avail - 1);
					if live_h > 0 {
						y += render_cell_rows(
							frame,
							Rect::new(area.x, y, area.width, live_h),
							&live_rows[..live_h as usize],
						);
					}
				}
				if y < body_bottom {
					let act = build_activity_bar(
						turn,
						status.queued_prompts,
						status.active_subagents,
						status.queued_subagents,
						status.completed_subagents,
						status.live_turn_cost(),
						tick,
					);
					frame.render_widget(
						Paragraph::new(act),
						Rect::new(area.x, y, area.width, 1),
					);
					y += 1;
				}
			}

			// 3. Queued prompts drawer.
			if !status.queued_items.is_empty() && y < body_bottom {
				let drawer_lines =
					build_queued_prompts_drawer(status.queued_items, area.width);
				let drawer_h = (drawer_lines.len() as u16).min(body_bottom.saturating_sub(y));
				if drawer_h > 0 {
					frame.render_widget(
						Paragraph::new(drawer_lines),
						Rect::new(area.x, y, area.width, drawer_h),
					);
					y += drawer_h;
				}
			}

			// 4. Most recent committed rows for the active session tab.
			if y < body_bottom {
				let max_rows = (body_bottom - y).min(4) as usize;
				let recent =
					workbench.transcript_rows(workbench.active_id(), area.width, max_rows);
				if !recent.is_empty() {
					y += render_cell_rows(
						frame,
						Rect::new(area.x, y, area.width, recent.len() as u16),
						&recent,
					);
				}
			}

			// 5. Framed modal composer box.
			if geo.framed && y < area.bottom() {
				let top_b = build_composer_top_border(composer, area.width, busy);
				frame
					.render_widget(Paragraph::new(top_b), Rect::new(area.x, y, area.width, 1));
				y += 1;
			}
			if y < area.bottom() {
				let reserve_bottom = if geo.framed { 2u16 } else { 1u16 };
				let remaining = area.bottom().saturating_sub(y);
				let actual_comp_h = geo
					.comp_h
					.min(remaining.saturating_sub(reserve_bottom))
					.max(1)
					.min(remaining);
				let comp_rect = Rect::new(area.x, y, area.width, actual_comp_h);
				let display_lines: Vec<Line<'static>> = if geo.framed {
					let b_col = composer_border_color(mode, busy);
					raw_comp_lines
						.into_iter()
						.map(|line| frame_composer_line(line.spans, area.width, b_col))
						.collect()
				} else {
					raw_comp_lines
				};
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
				y += actual_comp_h;
			}
			if geo.framed && y < area.bottom().saturating_sub(1) {
				let bot_b = build_composer_bottom_border(composer, area.width, busy);
				frame
					.render_widget(Paragraph::new(bot_b), Rect::new(area.x, y, area.width, 1));
				y += 1;
			}

			// 6. Full-width Vim statusline footer with compact workbench hints.
			if y < area.bottom() {
				let hints = workbench::footer_hint_spans(area.width, status.turn.is_some());
				let ftr = build_footer_bar(composer, status, area.width, &hints);
				frame.render_widget(Paragraph::new(ftr), Rect::new(area.x, y, area.width, 1));
			}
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
