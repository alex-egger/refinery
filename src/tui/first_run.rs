//! The screen that asks what to fetch when there is no model on this machine yet.
//!
//! Shown once, before the splash, when refinery starts with no model installed and no key to
//! answer through. It holds the offers, what is ticked, and the keys that answer; the splash
//! takes the answer from there and shows each fetch's progress on it. A key can be pasted
//! instead, in which case nothing is fetched and the session is built on what the files say.

use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::{
	style::Style,
	text::{Line, Span},
};

use super::{
	boot::{clipped_to_width, human_size},
	secret::{SecretAnswer, SecretPrompt, api_key_prompt},
	theme::{ACCENT_OK, FLAME, TEXT_BODY, TEXT_DIM},
};
use crate::tui::cards::{bright, dim, muted};

/// Below this many columns, or [`COMPACT_MIN_HEIGHT`] rows, the screen falls back to its
/// compact form.
const WIDE_MIN_WIDTH: u16 = 60;
/// Rows under which the wide block would not sit comfortably.
const COMPACT_MIN_HEIGHT: u16 = 10;

/// The heading, in bright text.
const HEADING: &str = "No API key, and no model yet.";
/// Why the offers are here, one hard-wrapped row each.
const PARAGRAPH: [&str; 4] = [
	"refinery can answer through a small model served here, or through an API key.",
	"One chat model is fetched, and it answers; tick another to fetch that one",
	"instead. Each is downloaded once, checked against a pinned checksum, and",
	"/models adds, removes or switches one later.",
];
/// The keys, as the user reads them.
const KEYS: [&str; 2] = [
	"↑↓ move · space tick · ↵ fetch what is ticked",
	"a add an API key instead · esc not now",
];
/// Columns of air between the longest title and the size column.
const TITLE_TO_SIZE_AIR: usize = 5;

/// One model offered on the first run.
#[derive(Debug, Clone)]
pub(crate) struct Offer {
	pub id: String,
	pub title: String,
	pub bytes: u64,
	pub blurb: String,
	/// One of a kind, of which exactly one is fetched: ticking this unticks the others of its
	/// kind, and it cannot be unticked. The chat models are one such kind, and the ticked one is
	/// the one that answers.
	pub exclusive: bool,
	/// Whether it starts ticked: the first chat model, and the one that reads pictures beside it.
	pub ticked: bool,
}

/// What the user decided.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum FirstRunAnswer {
	/// Fetch the models whose ids these are.
	Fetch(Vec<String>),
	/// Answer through this API key instead, which is saved before the answer is returned.
	Key(String),
	/// Not now.
	NotNow,
}

/// Which of the two screens is up.
#[derive(Debug)]
enum View {
	Offers,
	Key(SecretPrompt),
}

/// The offers, which are ticked, where the cursor is, and which screen is up.
#[derive(Debug)]
pub(crate) struct FirstRun {
	offers: Vec<Offer>,
	/// One tick per offer, in offer order: the ones asked for to begin with, and one of a kind
	/// stays ticked.
	ticked: Vec<bool>,
	cursor: usize,
	view: View,
}

impl FirstRun {
	/// Each offer starts as ticked as it says.
	pub fn new(offers: Vec<Offer>) -> Self {
		let ticked = offers.iter().map(|offer| offer.ticked).collect();
		Self {
			offers,
			ticked,
			cursor: 0,
			view: View::Offers,
		}
	}

	/// One key. `Some` when the question is answered, `None` to carry on.
	pub fn key(&mut self, key: KeyEvent) -> Option<FirstRunAnswer> {
		if key.kind == KeyEventKind::Release {
			return None;
		}
		// While the key is being typed, every key is the key's: none of them tick an offer.
		if matches!(self.view, View::Key(_)) {
			let answer = match &mut self.view {
				View::Key(prompt) => prompt.key(key),
				View::Offers => None,
			};
			return match answer {
				Some(SecretAnswer::Typed(typed)) => Some(FirstRunAnswer::Key(typed)),
				Some(SecretAnswer::Cancelled) => {
					self.view = View::Offers;
					None
				}
				None => None,
			};
		}
		let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
		let has_offers = !self.offers.is_empty();
		match key.code {
			KeyCode::Up | KeyCode::Char('k') if has_offers => {
				self.cursor = (self.cursor + self.offers.len() - 1) % self.offers.len();
				None
			}
			KeyCode::Down | KeyCode::Char('j') if has_offers => {
				self.cursor = (self.cursor + 1) % self.offers.len();
				None
			}
			KeyCode::Char(' ') if has_offers => {
				self.tick(self.cursor);
				None
			}
			KeyCode::Char('a') => {
				self.view = View::Key(api_key_prompt(
					"refinery reads it from this start, and nothing is fetched.",
				));
				None
			}
			KeyCode::Enter => Some(self.answer()),
			KeyCode::Esc => Some(FirstRunAnswer::NotNow),
			KeyCode::Char('c') if ctrl => Some(FirstRunAnswer::NotNow),
			_ => None,
		}
	}

	/// Space on an offer. One of a kind cannot be unticked, and ticking it unticks the others of
	/// its kind: one chat model is always the one that answers.
	fn tick(&mut self, index: usize) {
		let exclusive = self.offers[index].exclusive;
		if self.ticked[index] {
			if !exclusive {
				self.ticked[index] = false;
			}
			return;
		}
		if exclusive {
			for (other, ticked) in self.offers.iter().zip(&mut self.ticked) {
				if other.exclusive {
					*ticked = false;
				}
			}
		}
		self.ticked[index] = true;
	}

	/// A paste, which is text for the key screen and nothing anywhere else.
	pub fn paste(&mut self, pasted: &str) {
		if let View::Key(prompt) = &mut self.view {
			prompt.paste(pasted);
		}
	}

	/// Say why the key could not be saved. The screen stays up, and the key with it.
	pub fn fail(&mut self, message: String) {
		if let View::Key(prompt) = &mut self.view {
			prompt.fail(message);
		}
	}

	/// The ids of the ticked offers, in offer order; nothing ticked means not now.
	fn answer(&self) -> FirstRunAnswer {
		let ids: Vec<String> = self
			.offers
			.iter()
			.zip(&self.ticked)
			.filter(|(_, ticked)| **ticked)
			.map(|(offer, _)| offer.id.clone())
			.collect();
		if ids.is_empty() {
			FirstRunAnswer::NotNow
		} else {
			FirstRunAnswer::Fetch(ids)
		}
	}

	/// The screen for a viewport `area_width` by `area_height`, centred vertically the way the
	/// splash is.
	pub fn render_lines(&self, area_width: u16, area_height: u16) -> Vec<Line<'static>> {
		if let View::Key(prompt) = &self.view {
			return prompt.render_lines(area_width, area_height);
		}
		let lines = if area_width < WIDE_MIN_WIDTH || area_height < COMPACT_MIN_HEIGHT {
			self.render_compact_lines(usize::from(area_width))
		} else {
			self.render_wide_lines(usize::from(area_width))
		};

		let pad = (usize::from(area_height).saturating_sub(lines.len())) / 2;
		std::iter::repeat_n(Line::default(), pad)
			.chain(lines)
			.collect()
	}

	/// The heading, the paragraph, the offers and the keys, centred on the widest row.
	fn render_wide_lines(&self, width: usize) -> Vec<Line<'static>> {
		let mut lines: Vec<Line<'static>> =
			vec![Line::from(bright(HEADING.to_string())), Line::default()];
		for paragraph in PARAGRAPH {
			for row in wrapped(paragraph, width) {
				lines.push(Line::from(muted(row)));
			}
		}
		lines.push(Line::default());

		let title_w = self
			.offers
			.iter()
			.map(|offer| offer.title.chars().count())
			.max()
			.unwrap_or(0);
		let size_w = self
			.offers
			.iter()
			.map(|offer| human_size(offer.bytes).chars().count())
			.max()
			.unwrap_or(0);
		for index in 0..self.offers.len() {
			let row = self.offer_row(index, title_w, size_w + TITLE_TO_SIZE_AIR);
			lines.push(Line::from(row));
		}
		lines.push(Line::default());
		for keys in KEYS {
			lines.push(Line::from(dim(keys.to_string())));
		}

		for line in &mut lines {
			line.spans = clipped_to_width(std::mem::take(&mut line.spans), width);
		}
		// The whole block is centred on its widest row, as the splash centres on its wordmark.
		let widest = lines.iter().map(Line::width).max().unwrap_or(0);
		let margin = " ".repeat(width.saturating_sub(widest) / 2);
		for line in &mut lines {
			line.spans.insert(0, Span::raw(margin.clone()));
		}
		lines
	}

	/// One offer row: the tick bullet, the title, the size and the blurb, columns lined up.
	fn offer_row(
		&self,
		index: usize,
		title_w: usize,
		size_field: usize,
	) -> Vec<Span<'static>> {
		let offer = &self.offers[index];
		let ticked = self.ticked[index];
		let (bullet, bullet_color) = if ticked {
			("●", ACCENT_OK)
		} else {
			("○", TEXT_DIM)
		};
		let title_color = if index == self.cursor {
			FLAME
		} else {
			TEXT_BODY
		};
		vec![
			Span::raw("  "),
			Span::styled(format!("{bullet} "), Style::default().fg(bullet_color)),
			Span::styled(
				format!("{:<width$}", offer.title, width = title_w),
				Style::default().fg(title_color),
			),
			muted(format!(
				"{:>width$}",
				human_size(offer.bytes),
				width = size_field
			)),
			dim("   "),
			dim(offer.blurb.clone()),
		]
	}

	/// The heading, bare offer rows and the keys, each cut to the width.
	fn render_compact_lines(&self, width: usize) -> Vec<Line<'static>> {
		let mut lines = vec![Line::from(clipped_to_width(
			vec![bright(HEADING.to_string())],
			width,
		))];
		for index in 0..self.offers.len() {
			let offer = &self.offers[index];
			let ticked = self.ticked[index];
			let (bullet, bullet_color) = if ticked {
				("●", ACCENT_OK)
			} else {
				("○", TEXT_DIM)
			};
			let title_color = if index == self.cursor {
				FLAME
			} else {
				TEXT_BODY
			};
			let row = vec![
				Span::styled(format!("{bullet} "), Style::default().fg(bullet_color)),
				Span::styled(offer.title.clone(), Style::default().fg(title_color)),
				muted(format!(" · {}", human_size(offer.bytes))),
			];
			lines.push(Line::from(clipped_to_width(row, width)));
		}
		for keys in KEYS {
			lines.push(Line::from(clipped_to_width(
				vec![dim(keys.to_string())],
				width,
			)));
		}
		lines
	}
}

/// Wrap one paragraph row into rows of at most `max_w` display columns, breaking on spaces.
pub(super) fn wrapped(text: &str, max_w: usize) -> Vec<String> {
	let mut rows: Vec<String> = Vec::new();
	let mut row = String::new();
	let mut row_w = 0usize;
	for word in text.split(' ') {
		let word_w = word.chars().count();
		if !row.is_empty() && row_w + 1 + word_w > max_w {
			rows.push(std::mem::take(&mut row));
			row_w = 0;
		}
		if !row.is_empty() {
			row.push(' ');
			row_w += 1;
		}
		row.push_str(word);
		row_w += word_w;
	}
	if !row.is_empty() {
		rows.push(row);
	}
	rows
}

#[cfg(test)]
mod tests;
