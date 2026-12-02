//! Soft-wrapped visual line rendering and terminal `(x, y)` cursor projection for [`Composer`].

use ratatui::{
	style::{Modifier, Style},
	text::{Line, Span},
};

use super::{Composer, VimMode};
use crate::loop_v1::tui::theme::{
	ACCENT_WARN, BORDER_DIM, BRAND_CYAN, BRAND_VIOLET, TEXT_BRIGHT, TEXT_DIM, TEXT_MUTED,
};

impl Composer {
	pub(crate) fn visual_lines(
		&self,
		width: u16,
		busy: bool,
	) -> (Vec<Line<'static>>, u16, u16) {
		let usable_w = width.saturating_sub(2).max(4) as usize;
		let prompt_color = match self.mode {
			VimMode::Normal => ACCENT_WARN,
			VimMode::Command => BRAND_VIOLET,
			VimMode::Insert if busy => BRAND_VIOLET,
			VimMode::Insert => BRAND_CYAN,
		};
		let lead_style = Style::default()
			.fg(prompt_color)
			.add_modifier(Modifier::BOLD);

		// In `:command` mode, show dimmed draft lines (if any) + active `:command` bar at bottom
		if self.mode == VimMode::Command {
			let mut lines = Vec::new();
			if !self.text.is_empty() {
				for (idx, raw_line) in self.text.split('\n').take(3).enumerate() {
					let pfx = if idx == 0 { "❯ " } else { "│ " };
					lines.push(Line::from(vec![
						Span::styled(pfx, Style::default().fg(BORDER_DIM)),
						Span::styled(raw_line.to_string(), Style::default().fg(TEXT_MUTED)),
					]));
				}
			}
			let cmd_y = lines.len() as u16;
			let before_w = Span::raw(&self.cmd_text[..self.cmd_cursor]).width();
			let cmd_x = (1 + before_w).min(width.saturating_sub(1) as usize) as u16;
			lines.push(Line::from(vec![
				Span::styled(
					":",
					Style::default()
						.fg(BRAND_VIOLET)
						.add_modifier(Modifier::BOLD),
				),
				Span::styled(self.cmd_text.clone(), Style::default().fg(TEXT_BRIGHT)),
			]));
			return (lines, cmd_x, cmd_y);
		}

		if self.text.is_empty() {
			let placeholder = match (self.mode, busy) {
				(VimMode::Normal, _) => "NORMAL — press i to insert, : for commands, /help…",
				(_, true) => "type a prompt to queue next (Esc for Normal mode)…",
				(_, false) => "ask anything, press Esc for Vim Normal mode, or /help…",
			};
			return (
				vec![Line::from(vec![
					Span::styled("❯ ", lead_style),
					Span::styled(placeholder, Style::default().fg(TEXT_DIM)),
				])],
				2,
				0,
			);
		}

		let mut visual_lines: Vec<Line<'static>> = Vec::new();
		let mut cursor_x: u16 = 2;
		let mut cursor_y: u16 = 0;
		let mut byte_pos: usize = 0;
		let mut found_cursor = false;

		let raw_lines: Vec<&str> = self.text.split('\n').collect();
		for (line_idx, raw_line) in raw_lines.iter().enumerate() {
			let line_start = byte_pos;
			let line_end = line_start + raw_line.len();
			let prefix = if line_idx == 0 { "❯ " } else { "│ " };
			let prefix_style = if line_idx == 0 {
				lead_style
			} else {
				Style::default().fg(BORDER_DIM)
			};

			if raw_line.is_empty() {
				if !found_cursor && self.cursor >= line_start && self.cursor <= line_end {
					cursor_y = visual_lines.len() as u16;
					cursor_x = 2;
					found_cursor = true;
				}
				visual_lines.push(Line::from(vec![Span::styled(prefix, prefix_style)]));
			} else {
				let chars: Vec<(usize, char)> = raw_line.char_indices().collect();
				for (chunk_idx, chunk) in chars.chunks(usable_w).enumerate() {
					let chunk_prefix = if chunk_idx == 0 { prefix } else { "  " };
					let chunk_prefix_style = if chunk_idx == 0 {
						prefix_style
					} else {
						Style::default().fg(BORDER_DIM)
					};
					let chunk_str: String = chunk.iter().map(|(_, c)| *c).collect();
					let chunk_first_byte = line_start + chunk[0].0;
					let chunk_last_byte = chunk
						.last()
						.map(|(off, c)| line_start + *off + c.len_utf8())
						.unwrap_or(chunk_first_byte);

					if !found_cursor
						&& self.cursor >= chunk_first_byte
						&& self.cursor <= chunk_last_byte
					{
						let prefix_str: String = chunk
							.iter()
							.take_while(|(off, _)| line_start + *off < self.cursor)
							.map(|(_, c)| *c)
							.collect();
						let col = Span::raw(prefix_str).width();
						if col < usable_w || chunk_last_byte == line_end {
							cursor_y = visual_lines.len() as u16;
							cursor_x = 2 + col as u16;
							found_cursor = true;
						}
					}

					visual_lines.push(Line::from(vec![
						Span::styled(chunk_prefix, chunk_prefix_style),
						Span::styled(chunk_str, Style::default().fg(TEXT_BRIGHT)),
					]));
				}
			}

			byte_pos = line_end + 1;
		}

		(visual_lines, cursor_x, cursor_y)
	}
}
