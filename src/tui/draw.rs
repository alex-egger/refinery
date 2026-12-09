//! The frame itself: header rule and tabs, transcript tail, live region, deck, input box
//! with its border sweep, and the status line, laid out by [`super::layout`].
//!
//! Submodules:
//! - [`header`]: the mascot, its rule, and the tabs standing on it.
//! - [`live_rows`]: the rows between the transcript and the input box, and which of them win.
//! - [`composer_box`]: the input box, its border sweep, and the cursor inside it.

use std::{io, time::Duration};

use crossterm::{cursor::SetCursorStyle, execute};
use ratatui::{
	buffer::Cell,
	layout::Rect,
	text::Line,
	widgets::{Clear, Paragraph},
};

use crate::Result;

use super::chrome::{build_status_line, build_tab_line, composer_border_color};
use super::{
	BootState, FirstRun, InlineTui, SWEEP, Workbench,
	composer::{Composer, VimMode},
	deck::build_deck_lines,
	layout::workbench_geometry,
	mascot,
	render::render_plain_lines_to_rows,
	state::StatusSnapshot,
};

mod composer_box;
mod header;
mod live_rows;

use composer_box::{ComposerBox, render_composer_box};
use header::render_header;
use live_rows::collect_live_rows;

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

impl InlineTui {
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

			let live_rows = collect_live_rows(workbench, composer, status, area, tick);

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
			// 1. Header: the refinery on a rule at the top-left of the window, the rule on to the edge,
			// and the tabs standing on it, the active one on a lit piece of the rule.
			let tab_line = (geo.header_h > 0)
				.then(|| {
					let room = usize::from(area.width - mascot::COLS - 1);
					build_tab_line(workbench.tabs(), workbench.active_index(), room)
				})
				.flatten();
			render_header(frame, area, geo.header_h, &sprite, tab_line.as_ref());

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

			// 5. Input box, with the sweep a just-landed turn leaves across its top border.
			render_composer_box(
				frame,
				area,
				y,
				&geo,
				ComposerBox {
					lines: raw_comp_lines,
					cursor_x: cur_x,
					cursor_y: cur_y,
					border: composer_border_color(mode),
					sweep,
				},
			);

			// 6. Status line, always the last row. It carries the key hints only when the terminal
			// is too small for the deck, and counts the tabs only when there is no rule to stand
			// them on. A game waiting on this tab for a ruling says so in their place.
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
				crate::wargame::tabs::hint_for(workbench.active_id()).as_deref(),
			);
			frame.render_widget(
				Paragraph::new(status_line),
				Rect::new(area.x, area.bottom() - 1, area.width, 1),
			);
		})?;
		Ok(())
	}

	/// Render the animated startup card inside the inline viewport.
	pub fn draw_boot(&mut self, boot: &BootState, elapsed: Duration) -> Result<()> {
		self.draw_full(|width, height, tick| boot.render_lines(width, height, tick, elapsed))
	}

	/// Render the screen that asks which models to fetch, before the splash.
	pub fn draw_first_run(&mut self, ask: &FirstRun) -> Result<()> {
		self.draw_full(|width, height, _| ask.render_lines(width, height))
	}

	/// Render rows that take the viewport from its top: `lines`, for its size, and as many of them
	/// as fit.
	fn draw_full(
		&mut self,
		lines: impl FnOnce(u16, u16, usize) -> Vec<Line<'static>>,
	) -> Result<()> {
		let tick = self.tick;
		self.terminal.draw(|frame| {
			let area = frame.area();
			frame.render_widget(Clear, area);
			if area.height == 0 || area.width < 10 {
				return;
			}
			let lines = lines(area.width, area.height, tick);
			let h = (lines.len() as u16).min(area.height);
			frame.render_widget(
				Paragraph::new(lines),
				Rect::new(area.x, area.y, area.width, h),
			);
		})?;
		Ok(())
	}
}
