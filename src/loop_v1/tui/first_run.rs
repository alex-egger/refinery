//! The screen that asks what to fetch when there is no model on this machine yet.
//!
//! Shown once, before the splash, when refinery starts with no model installed and no key to
//! answer through. It holds the offers, what is ticked, and the keys that answer; the splash
//! takes the answer from there and shows each fetch's progress on it.

use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::{
	style::Style,
	text::{Line, Span},
};

use super::{
	boot::{clipped_to_width, human_size},
	theme::{ACCENT_OK, BRAND_CYAN, TEXT_BODY, TEXT_BRIGHT, TEXT_DIM, TEXT_MUTED},
};

/// Below this many columns, or [`COMPACT_MIN_HEIGHT`] rows, the screen falls back to its
/// compact form.
const WIDE_MIN_WIDTH: u16 = 60;
/// Rows under which the wide block would not sit comfortably.
const COMPACT_MIN_HEIGHT: u16 = 10;

/// The heading, in bright text.
const HEADING: &str = "No model on this machine yet.";
/// Why the offers are here, one hard-wrapped row each.
const PARAGRAPH: [&str; 3] = [
	"With no API key, refinery answers through a small model served here.",
	"Each is downloaded once, checked against a pinned checksum, and /models",
	"adds or removes one later.",
];
/// The keys, as the user reads them.
const KEYS: &str = "↑↓ move · space tick · ↵ fetch what is ticked · esc not now";
/// Columns of air between the longest title and the size column.
const TITLE_TO_SIZE_AIR: usize = 5;

/// One model offered on the first run.
#[derive(Debug, Clone)]
pub(crate) struct Offer {
	pub id: String,
	pub title: String,
	pub bytes: u64,
	pub blurb: String,
	/// The one the agent cannot run without: it cannot be unticked.
	pub required: bool,
	/// Whether it starts ticked: the one that is needed, and the one that reads pictures beside
	/// it. Asked about a picture with no vision model, the model on this machine draws a new one
	/// and tells the user that is the picture.
	pub ticked: bool,
}

/// What the user decided.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum FirstRunAnswer {
	/// Fetch the models whose ids these are.
	Fetch(Vec<String>),
	/// Not now.
	NotNow,
}

/// The offers, which are ticked, and where the cursor is.
#[derive(Debug)]
pub(crate) struct FirstRun {
	offers: Vec<Offer>,
	/// One tick per offer, in offer order: the ones asked for to begin with, and the one that is
	/// needed stays ticked.
	ticked: Vec<bool>,
	cursor: usize,
}

impl FirstRun {
	/// Each offer starts as ticked as it says.
	pub fn new(offers: Vec<Offer>) -> Self {
		let ticked = offers.iter().map(|offer| offer.ticked).collect();
		Self {
			offers,
			ticked,
			cursor: 0,
		}
	}

	/// One key. `Some` when the question is answered, `None` to carry on.
	pub fn key(&mut self, key: KeyEvent) -> Option<FirstRunAnswer> {
		if key.kind == KeyEventKind::Release {
			return None;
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
				if !self.offers[self.cursor].required {
					self.ticked[self.cursor] = !self.ticked[self.cursor];
				}
				None
			}
			KeyCode::Enter => Some(self.answer()),
			KeyCode::Esc => Some(FirstRunAnswer::NotNow),
			KeyCode::Char('c') if ctrl => Some(FirstRunAnswer::NotNow),
			_ => None,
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
		let mut lines: Vec<Line<'static>> = vec![
			Line::from(Span::styled(
				HEADING.to_string(),
				Style::default().fg(TEXT_BRIGHT),
			)),
			Line::default(),
		];
		for paragraph in PARAGRAPH {
			for row in wrapped(paragraph, width) {
				lines.push(Line::from(Span::styled(
					row,
					Style::default().fg(TEXT_MUTED),
				)));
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
		lines.push(Line::from(Span::styled(
			KEYS.to_string(),
			Style::default().fg(TEXT_DIM),
		)));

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
			BRAND_CYAN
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
			Span::styled(
				format!("{:>width$}", human_size(offer.bytes), width = size_field),
				Style::default().fg(TEXT_MUTED),
			),
			Span::styled("   ", Style::default().fg(TEXT_DIM)),
			Span::styled(offer.blurb.clone(), Style::default().fg(TEXT_DIM)),
		]
	}

	/// The heading, bare offer rows and the keys, each cut to the width.
	fn render_compact_lines(&self, width: usize) -> Vec<Line<'static>> {
		let mut lines = vec![Line::from(Span::styled(
			HEADING.to_string(),
			Style::default().fg(TEXT_BRIGHT),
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
				BRAND_CYAN
			} else {
				TEXT_BODY
			};
			let row = vec![
				Span::styled(format!("{bullet} "), Style::default().fg(bullet_color)),
				Span::styled(offer.title.clone(), Style::default().fg(title_color)),
				Span::styled(
					format!(" · {}", human_size(offer.bytes)),
					Style::default().fg(TEXT_MUTED),
				),
			];
			lines.push(Line::from(clipped_to_width(row, width)));
		}
		lines.push(Line::from(clipped_to_width(
			vec![Span::styled(
				KEYS.to_string(),
				Style::default().fg(TEXT_DIM),
			)],
			width,
		)));
		lines
	}
}

/// Wrap one paragraph row into rows of at most `max_w` display columns, breaking on spaces.
fn wrapped(text: &str, max_w: usize) -> Vec<String> {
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
mod tests {
	use super::*;

	fn key(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
		KeyEvent::new(code, modifiers)
	}

	fn offers() -> Vec<Offer> {
		vec![
			Offer {
				id: "lfm2.5-1.2b-instruct".to_string(),
				title: "LFM2.5-1.2B-Instruct".to_string(),
				bytes: 730_895_168,
				blurb: "answers with no key".to_string(),
				required: true,
				ticked: true,
			},
			Offer {
				id: "lfm2.5-vl-450m".to_string(),
				title: "LFM2.5-VL-450M".to_string(),
				bytes: 902_225_610,
				blurb: "reads pictures".to_string(),
				required: false,
				ticked: true,
			},
			Offer {
				id: "sd-turbo".to_string(),
				title: "SD-Turbo".to_string(),
				bytes: 2_580_060_470,
				blurb: "draws pictures".to_string(),
				required: false,
				ticked: false,
			},
		]
	}

	fn screen() -> FirstRun {
		FirstRun::new(offers())
	}

	fn drawn(lines: &[Line<'static>]) -> Vec<String> {
		lines.iter().map(Line::to_string).collect()
	}

	#[test]
	fn the_chat_model_and_the_vision_model_start_ticked_and_drawing_does_not() {
		let first = screen();
		assert_eq!(first.ticked, vec![true, true, false]);

		let lines = drawn(&first.render_lines(80, 24));
		assert!(lines.iter().any(|l| l.contains("● LFM2.5-1.2B-Instruct")));
		assert!(lines.iter().any(|l| l.contains("● LFM2.5-VL-450M")));
		assert!(lines.iter().any(|l| l.contains("○ SD-Turbo")));
		assert!(lines.iter().all(|l| !l.contains("○ LFM2.5-1.2B")));
	}

	#[test]
	fn the_cursor_moves_and_wraps() {
		let mut first = screen();
		first.key(key(KeyCode::Down, KeyModifiers::NONE));
		assert_eq!(first.cursor, 1);
		first.key(key(KeyCode::Char('j'), KeyModifiers::NONE));
		assert_eq!(first.cursor, 2);
		first.key(key(KeyCode::Down, KeyModifiers::NONE));
		assert_eq!(first.cursor, 0);
		first.key(key(KeyCode::Up, KeyModifiers::NONE));
		assert_eq!(first.cursor, 2);
		first.key(key(KeyCode::Char('k'), KeyModifiers::NONE));
		assert_eq!(first.cursor, 1);
	}

	#[test]
	fn space_ticks_and_unticks_the_offer_under_the_cursor() {
		let mut first = screen();
		first.key(key(KeyCode::Down, KeyModifiers::NONE));
		first.key(key(KeyCode::Char(' '), KeyModifiers::NONE));
		assert_eq!(first.ticked, vec![true, false, false]);
		first.key(key(KeyCode::Char(' '), KeyModifiers::NONE));
		assert_eq!(first.ticked, vec![true, true, false]);
		first.key(key(KeyCode::Down, KeyModifiers::NONE));
		first.key(key(KeyCode::Char(' '), KeyModifiers::NONE));
		assert_eq!(first.ticked, vec![true, true, true]);
	}

	#[test]
	fn enter_returns_the_ticked_ids_in_offer_order() {
		let mut first = screen();
		first.key(key(KeyCode::Down, KeyModifiers::NONE));
		first.key(key(KeyCode::Char(' '), KeyModifiers::NONE)); // the second leaves
		first.key(key(KeyCode::Down, KeyModifiers::NONE));
		first.key(key(KeyCode::Char(' '), KeyModifiers::NONE)); // the third joins the first
		assert_eq!(
			first.key(key(KeyCode::Enter, KeyModifiers::NONE)),
			Some(FirstRunAnswer::Fetch(vec![
				"lfm2.5-1.2b-instruct".to_string(),
				"sd-turbo".to_string(),
			]))
		);
	}

	#[test]
	fn the_model_that_is_needed_stays_ticked() {
		let mut first = screen();
		// The agent cannot run without the first one, so space does not untick it.
		first.key(key(KeyCode::Char(' '), KeyModifiers::NONE));
		assert_eq!(first.ticked, vec![true, true, false]);
		// And the one beside it can leave.
		first.key(key(KeyCode::Down, KeyModifiers::NONE));
		first.key(key(KeyCode::Char(' '), KeyModifiers::NONE));
		assert_eq!(
			first.key(key(KeyCode::Enter, KeyModifiers::NONE)),
			Some(FirstRunAnswer::Fetch(vec![
				"lfm2.5-1.2b-instruct".to_string()
			]))
		);
	}

	#[test]
	fn enter_with_nothing_ticked_and_escape_are_not_now() {
		let mut nothing = FirstRun::new(vec![offers()[1].clone(), offers()[2].clone()]);
		assert_eq!(
			nothing.key(key(KeyCode::Char(' '), KeyModifiers::NONE)), // untick the first of these
			None
		);
		assert_eq!(
			nothing.key(key(KeyCode::Enter, KeyModifiers::NONE)),
			Some(FirstRunAnswer::NotNow)
		);

		let mut second = screen();
		assert_eq!(
			second.key(key(KeyCode::Esc, KeyModifiers::NONE)),
			Some(FirstRunAnswer::NotNow)
		);
	}

	#[test]
	fn control_c_answers_not_now() {
		let mut first = screen();
		assert_eq!(
			first.key(key(KeyCode::Char('c'), KeyModifiers::CONTROL)),
			Some(FirstRunAnswer::NotNow)
		);
	}

	#[test]
	fn a_release_and_a_stray_key_are_ignored() {
		let mut first = screen();
		let release =
			KeyEvent::new_with_kind(KeyCode::Enter, KeyModifiers::NONE, KeyEventKind::Release);
		assert_eq!(first.key(release), None);
		assert_eq!(first.key(key(KeyCode::Char('x'), KeyModifiers::NONE)), None);
		assert_eq!(first.ticked, vec![true, true, false]);
		assert_eq!(first.cursor, 0);
	}

	#[test]
	fn every_line_fits_in_40_80_and_120_columns() {
		for width in [40u16, 80, 120] {
			for height in [9u16, 24] {
				for line in screen().render_lines(width, height) {
					let text = line.to_string();
					assert!(
						line.width() <= usize::from(width),
						"{text} does not fit {width} columns",
					);
				}
			}
		}
	}

	#[test]
	fn the_wide_text_is_shown_at_80_columns_and_the_compact_one_at_40() {
		let wide = drawn(&screen().render_lines(80, 24));
		let heading = wide
			.iter()
			.find(|l| l.contains(HEADING))
			.expect("the heading is on the wide screen");
		assert!(heading.starts_with("    No model"), "{heading:?}"); // centred on the widest row
		assert!(wide.iter().any(|l| l.contains("With no API key")));
		assert!(wide.iter().any(|l| l.contains("731 MB")));
		assert!(wide.iter().any(|l| l.contains("answers with no key")));
		assert!(wide.iter().any(|l| l.contains("esc not now")));

		let compact = drawn(&screen().render_lines(40, 9));
		assert!(compact.iter().any(|l| l.contains(HEADING)));
		assert!(
			compact
				.iter()
				.any(|l| l.contains("● LFM2.5-1.2B-Instruct · 731 MB"))
		);
		assert!(compact.iter().all(|l| !l.contains("With no API key")));
		assert!(compact.iter().all(|l| !l.contains("answers with no key")));
		assert!(compact.iter().any(|l| l.contains("move"))); // the key line, cut to the width
	}
}
