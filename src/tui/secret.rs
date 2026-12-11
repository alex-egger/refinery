//! A prompt for something that must not be shown: the keys are taken, and only dots are drawn.
//!
//! It is the one place a key is typed into refinery. Nothing typed here reaches the transcript,
//! the scrollback or a log, and the answer is handed to whoever asked for it and kept nowhere.

use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::{
	style::Style,
	text::{Line, Span},
};

use super::{
	boot::clipped_to_width,
	first_run::wrapped,
	theme::{ACCENT_ERR, FLAME},
};
use crate::tui::cards::{bright, dim, muted};

/// The most a key may hold; a longer one is not a key.
const MAX: usize = 512;
/// How many dots are drawn for a key, however long it is.
const DOTS: usize = 40;

/// What the prompt was answered with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SecretAnswer {
	/// What was typed, trimmed.
	Typed(String),
	/// Nothing was saved.
	Cancelled,
}

/// A title, the lines that say where what is typed goes, the keys, and what has been typed.
#[derive(Debug, Clone)]
pub(crate) struct SecretPrompt {
	title: String,
	note: Vec<String>,
	keys: String,
	typed: String,
	error: Option<String>,
}

impl SecretPrompt {
	pub fn new(title: &str, note: Vec<String>, keys: &str) -> Self {
		Self {
			title: title.to_string(),
			note,
			keys: keys.to_string(),
			typed: String::new(),
			error: None,
		}
	}

	/// One key. `Some` when the prompt is answered, `None` to carry on.
	pub fn key(&mut self, key: KeyEvent) -> Option<SecretAnswer> {
		if key.kind == KeyEventKind::Release {
			return None;
		}
		let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
		match key.code {
			KeyCode::Esc => Some(SecretAnswer::Cancelled),
			KeyCode::Char('c') if ctrl => Some(SecretAnswer::Cancelled),
			KeyCode::Enter => {
				let typed = self.typed.trim().to_string();
				if typed.is_empty() {
					Some(SecretAnswer::Cancelled)
				} else {
					Some(SecretAnswer::Typed(typed))
				}
			}
			KeyCode::Backspace => {
				self.typed.pop();
				self.error = None;
				None
			}
			KeyCode::Char(c) if !ctrl && !key.modifiers.contains(KeyModifiers::ALT) => {
				self.error = None;
				if self.typed.chars().count() < MAX {
					self.typed.push(c);
				}
				None
			}
			_ => None,
		}
	}

	/// A paste is typed, as it is in the composer: only what a key can hold.
	pub fn paste(&mut self, pasted: &str) {
		self.error = None;
		for c in pasted.chars().filter(|c| !c.is_control()) {
			if self.typed.chars().count() >= MAX {
				break;
			}
			self.typed.push(c);
		}
	}

	/// Say why what was typed could not be saved. The prompt stays up, and what was typed with it.
	pub fn fail(&mut self, message: String) {
		self.error = Some(message);
	}

	/// How much has been typed, for the tests: the length, never the text.
	#[cfg(test)]
	pub fn len(&self) -> usize {
		self.typed.chars().count()
	}

	/// The screen for a viewport `area_width` by `area_height`, centred the way the splash is.
	pub fn render_lines(&self, area_width: u16, area_height: u16) -> Vec<Line<'static>> {
		let width = usize::from(area_width);
		let mut lines: Vec<Line<'static>> =
			vec![Line::from(bright(self.title.clone())), Line::default()];
		for paragraph in &self.note {
			for row in wrapped(paragraph, width) {
				lines.push(Line::from(muted(row)));
			}
		}
		lines.push(Line::default());
		lines.push(Line::from(Span::styled(
			format!("  {}", self.dots()),
			Style::default().fg(FLAME),
		)));
		lines.push(Line::default());
		if let Some(error) = &self.error {
			for row in wrapped(error, width) {
				lines.push(Line::from(Span::styled(
					row,
					Style::default().fg(ACCENT_ERR),
				)));
			}
			lines.push(Line::default());
		}
		lines.push(Line::from(dim(self.keys.clone())));

		for line in &mut lines {
			line.spans = clipped_to_width(std::mem::take(&mut line.spans), width);
		}
		let widest = lines.iter().map(Line::width).max().unwrap_or(0);
		let margin = " ".repeat(width.saturating_sub(widest) / 2);
		for line in &mut lines {
			line.spans.insert(0, Span::raw(margin.clone()));
		}
		let pad = (usize::from(area_height).saturating_sub(lines.len())) / 2;
		std::iter::repeat_n(Line::default(), pad)
			.chain(lines)
			.collect()
	}

	/// A dot for each character typed, a cursor where nothing is typed yet, and no more than
	/// [`DOTS`] of them: a key's length is not shown either.
	fn dots(&self) -> String {
		let typed = self.typed.chars().count();
		if typed == 0 {
			return "▏".to_string();
		}
		let mut out = "•".repeat(typed.min(DOTS));
		if typed > DOTS {
			out.push('…');
		}
		out
	}
}

/// The prompt for an API key, naming the file it is saved in. `effect` says when it is used.
pub(crate) fn api_key_prompt(effect: &str) -> SecretPrompt {
	let path = crate::dotenv::user_config_dir()
		.map(|dir| dir.join("config.toml").display().to_string())
		.unwrap_or_else(|| "your configuration file".to_string());
	SecretPrompt::new(
		"Paste an API key.",
		vec![
			format!("It is saved to {path}, where only you can read it."),
			effect.to_string(),
			"Nothing typed here is shown, and it goes nowhere else.".to_string(),
		],
		"↵ save · esc back",
	)
}

#[cfg(test)]
mod tests;
