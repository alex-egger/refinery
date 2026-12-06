//! The command palette overlay state and its exact-width lines.

use ratatui::{
	style::{Modifier, Style},
	text::{Line, Span},
};

use crate::loop_v1::tui::theme::{BRAND_CYAN, TEXT_DIM, TEXT_MUTED};

use super::command::{PaletteCommand, palette_commands};
use super::lines::{exact_width, truncate};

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

/// Exact-width palette overlay: query, selection, and navigation hints. Plain rows on the
/// terminal's own background; the selection is marked with the accent.
pub fn build_palette_lines(palette: &PaletteState, width: u16) -> Vec<Line<'static>> {
	let w = width as usize;
	if w == 0 {
		return Vec::new();
	}
	let dim = Style::default().fg(TEXT_DIM);
	let muted = Style::default().fg(TEXT_MUTED);
	let accent = Style::default().fg(BRAND_CYAN).add_modifier(Modifier::BOLD);
	let matches = palette.matches();
	let mut lines = Vec::with_capacity(matches.len().min(8) + 2);
	lines.push(exact_width(
		vec![
			Span::styled(" › ", accent),
			Span::styled(truncate(&palette.query, w.saturating_sub(4)), muted),
			Span::styled("▏", accent),
		],
		w,
	));
	for (idx, cmd) in matches.iter().take(8).enumerate() {
		let selected = idx == palette.selection.min(matches.len().saturating_sub(1));
		let (mark, label_style, hint_style) = if selected {
			("●", accent, muted)
		} else {
			(" ", muted, dim)
		};
		lines.push(exact_width(
			vec![
				Span::styled(format!("  {mark} "), label_style),
				Span::styled(format!("{:<12}", cmd.label), label_style),
				Span::styled(cmd.hint.to_string(), hint_style),
			],
			w,
		));
	}
	if matches.is_empty() {
		lines.push(exact_width(
			vec![Span::styled("   no matching command", dim)],
			w,
		));
	}
	lines.push(exact_width(
		vec![Span::styled(" ↑/↓ select · enter run · esc close", dim)],
		w,
	));
	lines
}
