//! The frame itself: header rule and tabs, transcript tail, live region, deck, input box
//! with its border sweep, and the status line, laid out by [`super::layout`].

use std::{io, time::Duration};

use crossterm::{cursor::SetCursorStyle, execute};
use ratatui::{
	buffer::Cell,
	layout::Rect,
	text::Line,
	widgets::{Clear, Paragraph},
};

use crate::Result;

use super::chrome::{
	build_approval_lines, build_composer_bottom_border, build_composer_top_border,
	build_queued_prompt_lines, build_status_line, build_tab_line, composer_border_color,
	frame_composer_line,
};
use super::{
	BootState, FirstRun, InlineTui, SWEEP, SWEEP_CELLS, Workbench,
	composer::{Composer, VimMode},
	deck::build_deck_lines,
	layout::workbench_geometry,
	mascot,
	render::{build_live_preview_rows, render_plain_lines_to_rows},
	state::StatusSnapshot,
	theme::BRAND_CYAN,
};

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

			// Rows between the transcript and the input box: overlays first, then the live turn
			// and any queued prompts. Only the latest of these fit once the frame is laid out.
			let mut live_rows: Vec<Vec<Cell>> = Vec::new();
			if workbench.palette().open {
				live_rows.extend(render_plain_lines_to_rows(
					&workbench.palette_lines(area.width),
					area.width,
				));
			}
			if workbench.picker().open {
				live_rows.extend(render_plain_lines_to_rows(
					&workbench.picker_lines(area.width),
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
			// 1. Header: the refinery on a rule at the top-left of the window, the rule on to the edge,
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
				crate::loop_v1::wargame::tabs::hint_for(workbench.active_id()).as_deref(),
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
