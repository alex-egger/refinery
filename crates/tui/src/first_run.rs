//! The screen that asks what to fetch when there is no model on this machine yet.
//!
//! Shown once, before the splash, when refinery starts with no model installed and no key to
//! answer through. It holds the offers, what is ticked, and the keys that answer; the splash
//! takes the answer from there and shows each fetch's progress on it. A key can be pasted
//! instead, in which case nothing is fetched and the session is built on what the files say.
//! The offers can also open a search of Hugging Face, whose stages live here beside them: the
//! screen stays a pure state machine over strings, and the loop that does the network hands it
//! words and takes its words back.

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
use crate::cards::{accent, body, bright, dim, err, muted};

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
	"s search Hugging Face · a add an API key instead · esc not now",
];
/// Columns of air between the longest title and the size column.
const TITLE_TO_SIZE_AIR: usize = 5;

/// The heading of the search box, in bright text.
const SEARCH_HEADING: &str = "Search Hugging Face.";
/// What the search box says under its heading, one row each.
const SEARCH_NOTES: [&str; 2] = [
	"Mixture-of-experts models come first: all of their parameters sit in memory, and only \
	 the active ones work.",
	"Only repositories from the publishers refinery lists are offered, pinned to a commit and \
	 a checksum when picked.",
];
/// Under the confirmation's lines: what agreeing to the install means.
const SEARCH_PIN: &str = "It is pinned now, and checked against that pin once it is here.";
/// The most a query may hold; a longer one is not a search.
const QUERY_MAX: usize = 512;

/// One model offered on the first run.
#[derive(Debug, Clone)]
pub struct Offer {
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
pub enum FirstRunAnswer {
	/// Fetch the models whose ids these are.
	Fetch(Vec<String>),
	/// Answer through this API key instead, which is saved before the answer is returned.
	Key(String),
	/// Not now.
	NotNow,
}

/// One model a search on Hugging Face returned. Everything on it is text for the screen; the
/// loop that gave it keeps the rest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchHit {
	/// `"Qwen/Qwen3-30B-A3B-GGUF"`; with the file, the key the loop resolves a pick by.
	pub repo: String,
	/// `"Qwen3-30B-A3B-GGUF"`, as the list shows it.
	pub title: String,
	/// `"17.3 GB · 30B in 3B active · comfortable · Qwen · 1.2M downloads"`.
	pub note: String,
	/// A mixture-of-experts model: marked, and the list says they come first.
	pub moe: bool,
	/// Its quantisations in the order they are offered; the first is the one the cursor starts
	/// on.
	pub quants: Vec<SearchQuant>,
}

/// One quantisation of a [`SearchHit`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchQuant {
	/// `"Qwen3-30B-A3B-Q4_K_M.gguf"`; with the repository, the key the loop resolves a pick by.
	pub file: String,
	/// `"Q4_K_M · 17.3 GB · comfortable"`, as the quantisation list shows it.
	pub note: String,
	/// The confirmation's heading, as the loop builds it from the file: `Install
	/// Qwen3-30B-A3B (Q4_K_M)?`.
	pub heading: String,
	/// The confirmation's lines, in order: publisher, licence, downloads; the commit and the
	/// sha256 it is pinned to; the size, about how much memory, and the fit.
	pub confirm: Vec<String>,
}

/// Which of the screens is up.
#[derive(Debug)]
enum View {
	Offers,
	Key(SecretPrompt),
	Search,
}

/// Where the search stands.
#[derive(Debug, Default, PartialEq, Eq)]
enum SearchStage {
	/// The words are being typed.
	#[default]
	Typing,
	/// The loop has the query and is out looking.
	Waiting,
	/// The loop said why the search came to nothing.
	Failed,
	/// The hits, however many.
	Results,
	/// One hit's quantisations.
	Quants,
	/// One quantisation, waiting to be agreed to.
	Confirm,
}

/// A search of Hugging Face, from the words typed to the file agreed to. It outlives its
/// screen: leaving the search to the offers keeps it, so `s` finds the words again.
#[derive(Debug, Default)]
struct Search {
	/// The words typed on the box, as Enter left them.
	query: String,
	stage: SearchStage,
	/// What the search came back with, in the order it is shown.
	hits: Vec<SearchHit>,
	/// Where the cursor is among the hits.
	cursor: usize,
	/// The hit whose quantisations or confirmation is on screen.
	hit: usize,
	/// Where the cursor is among the chosen hit's quantisations.
	quant: usize,
	/// The query Enter set, until the loop takes it.
	asked: Option<String>,
	/// The repository and file Enter set on the confirmation, until the loop takes it.
	pick: Option<(String, String)>,
	/// Why the search came to nothing, or who is listed when it came back empty.
	message: Option<String>,
	/// Why what was confirmed could not be recorded; shown on the confirmation until it is
	/// answered.
	error: Option<String>,
}

/// The offers, which are ticked, where the cursor is, and which screen is up.
#[derive(Debug)]
pub struct FirstRun {
	offers: Vec<Offer>,
	/// One tick per offer, in offer order: the ones asked for to begin with, and one of a kind
	/// stays ticked.
	ticked: Vec<bool>,
	cursor: usize,
	/// One row about this machine, under the paragraph; `None` where nothing was read.
	machine: Option<String>,
	view: View,
	/// The search on Hugging Face, as it stands; kept while its screen is down, so `s` finds
	/// the words again.
	search: Search,
}

impl FirstRun {
	/// Each offer starts as ticked as it says.
	pub fn new(offers: Vec<Offer>) -> Self {
		let ticked = offers.iter().map(|offer| offer.ticked).collect();
		Self {
			offers,
			ticked,
			cursor: 0,
			machine: None,
			view: View::Offers,
			search: Search::default(),
		}
	}

	/// With the line about this machine under the paragraph: `None` where nothing was read.
	pub fn on(mut self, machine: Option<String>) -> Self {
		self.machine = machine;
		self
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
				// The search is handled below; this arm only settles the match.
				View::Offers | View::Search => None,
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
		// While the search is up, every key is the search's: none of them tick an offer, and
		// none of them answers the first run.
		if matches!(self.view, View::Search) {
			self.search_key(key);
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
				self.tick(self.cursor);
				None
			}
			KeyCode::Char('s') => {
				self.view = View::Search;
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

	/// One key on the search. Esc steps back a stage — to the offers from the words — Enter
	/// steps forward or sets what the loop takes, and the rest types or moves the cursor.
	fn search_key(&mut self, key: KeyEvent) {
		let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
		// Ctrl+c is a way out everywhere, as it is on the key screen.
		let back = key.code == KeyCode::Esc || (ctrl && key.code == KeyCode::Char('c'));
		match self.search.stage {
			SearchStage::Typing => {
				if back {
					self.view = View::Offers;
					return;
				}
				match key.code {
					KeyCode::Enter => {
						let query = self.search.query.trim().to_string();
						self.search.query = query.clone();
						self.search.asked = Some(query);
						self.search.stage = SearchStage::Waiting;
					}
					KeyCode::Backspace => {
						self.search.query.pop();
					}
					// Ctrl is not typing, as it is not on the key screen.
					KeyCode::Char(c)
						if !ctrl
							&& !key.modifiers.contains(KeyModifiers::ALT)
							&& self.search.query.chars().count() < QUERY_MAX =>
					{
						self.search.query.push(c);
					}
					_ => {}
				}
			}
			SearchStage::Waiting | SearchStage::Failed => {
				if back {
					self.search.stage = SearchStage::Typing;
				}
			}
			SearchStage::Results => {
				if back {
					self.search.stage = SearchStage::Typing;
					return;
				}
				if self.search.hits.is_empty() {
					return;
				}
				match key.code {
					KeyCode::Up | KeyCode::Char('k') => {
						let len = self.search.hits.len();
						self.search.cursor = (self.search.cursor + len - 1) % len;
					}
					KeyCode::Down | KeyCode::Char('j') => {
						self.search.cursor = (self.search.cursor + 1) % self.search.hits.len();
					}
					KeyCode::Enter => {
						let into = self
							.search
							.hits
							.get(self.search.cursor)
							.is_some_and(|hit| !hit.quants.is_empty());
						if into {
							self.search.hit = self.search.cursor;
							self.search.quant = 0;
							self.search.stage = SearchStage::Quants;
						}
					}
					_ => {}
				}
			}
			SearchStage::Quants => {
				if back {
					self.search.stage = SearchStage::Results;
					return;
				}
				let count = self
					.search
					.hits
					.get(self.search.hit)
					.map_or(0, |hit| hit.quants.len());
				if count == 0 {
					return;
				}
				match key.code {
					KeyCode::Up | KeyCode::Char('k') => {
						self.search.quant = (self.search.quant + count - 1) % count;
					}
					KeyCode::Down | KeyCode::Char('j') => {
						self.search.quant = (self.search.quant + 1) % count;
					}
					KeyCode::Enter => self.search.stage = SearchStage::Confirm,
					_ => {}
				}
			}
			SearchStage::Confirm => {
				if back {
					self.search.stage = SearchStage::Quants;
					self.search.error = None;
					return;
				}
				if key.code == KeyCode::Enter {
					let pick = self.search.hits.get(self.search.hit).and_then(|hit| {
						hit.quants
							.get(self.search.quant)
							.map(|quant| (hit.repo.clone(), quant.file.clone()))
					});
					if let Some(pick) = pick {
						self.search.pick = Some(pick);
					}
				}
			}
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

	/// A paste, which is text for the key screen and for the search box, and nothing anywhere
	/// else.
	pub fn paste(&mut self, pasted: &str) {
		match &mut self.view {
			View::Key(prompt) => prompt.paste(pasted),
			View::Search => self.search.paste(pasted),
			View::Offers => {}
		}
	}

	/// Say why the key could not be saved, or why the model that was confirmed could not be
	/// recorded. The screen stays up, and the key or the pick with it.
	pub fn fail(&mut self, message: String) {
		match &mut self.view {
			View::Key(prompt) => prompt.fail(message),
			View::Search => self.search.fail(message),
			View::Offers => {}
		}
	}

	/// The words to search for, once Enter was pressed on the search box; taken by the loop. An
	/// empty string asks for the popular ones.
	pub fn take_query(&mut self) -> Option<String> {
		self.search.asked.take()
	}

	/// What the search came back with. An empty list leaves the screen to [`Self::nothing`],
	/// whose word says who is listed.
	pub fn results(&mut self, hits: Vec<SearchHit>) {
		self.search.stage = SearchStage::Results;
		self.search.hits = hits;
		self.search.cursor = 0;
		self.search.message = None;
	}

	/// Say why the search came to nothing. Esc takes the words back to the box.
	pub fn search_failed(&mut self, message: String) {
		self.search.stage = SearchStage::Failed;
		self.search.message = Some(message);
	}

	/// Say who is listed, when the search came back with nothing: the one row under the heading
	/// that says so.
	pub fn nothing(&mut self, message: String) {
		self.search.stage = SearchStage::Results;
		self.search.hits.clear();
		self.search.cursor = 0;
		self.search.message = Some(message);
	}

	/// The repository and the file confirmed, once Enter was pressed on the confirmation; taken
	/// by the loop, which pins and records the model and then calls [`Self::picked`].
	pub fn take_pick(&mut self) -> Option<(String, String)> {
		self.search.pick.take()
	}

	/// A model the loop just recorded: on the offers as the one chat model that is ticked, with
	/// the cursor on it, and the search put away.
	pub fn picked(&mut self, mut offer: Offer) {
		offer.exclusive = true;
		offer.ticked = true;
		let index = self.offers.len();
		self.offers.push(offer);
		self.ticked.push(true);
		// The chat models are one of a kind, and the new one is it: the others step aside.
		for (other, ticked) in self.offers.iter().zip(&mut self.ticked) {
			if other.exclusive {
				*ticked = false;
			}
		}
		self.ticked[index] = true;
		self.cursor = index;
		self.view = View::Offers;
		self.search = Search::default();
	}

	/// Whether a search view is up.
	pub fn in_search(&self) -> bool {
		matches!(self.view, View::Search)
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
		if matches!(self.view, View::Search) {
			return self.search.render_lines(area_width, area_height);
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

	/// The heading, the paragraph, the machine, the offers and the keys, centred on the widest
	/// row.
	fn render_wide_lines(&self, width: usize) -> Vec<Line<'static>> {
		let mut lines: Vec<Line<'static>> =
			vec![Line::from(bright(HEADING.to_string())), Line::default()];
		for paragraph in PARAGRAPH {
			for row in wrapped(paragraph, width) {
				lines.push(Line::from(muted(row)));
			}
		}
		// The machine, when it was read: one quiet row between the why and the offers.
		if let Some(machine) = &self.machine {
			lines.push(Line::from(dim(machine.clone())));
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

	/// The heading, the machine, bare offer rows and the keys, each cut to the width.
	fn render_compact_lines(&self, width: usize) -> Vec<Line<'static>> {
		let mut lines = vec![Line::from(clipped_to_width(
			vec![bright(HEADING.to_string())],
			width,
		))];
		if let Some(machine) = &self.machine {
			lines.push(Line::from(clipped_to_width(
				vec![dim(machine.clone())],
				width,
			)));
		}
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

impl Search {
	/// A paste is typed, as it is on the key screen: only what a query can hold, and only on
	/// the box.
	fn paste(&mut self, pasted: &str) {
		if self.stage != SearchStage::Typing {
			return;
		}
		for c in pasted.chars().filter(|c| !c.is_control()) {
			if self.query.chars().count() >= QUERY_MAX {
				break;
			}
			self.query.push(c);
		}
	}

	/// Say why what was confirmed could not be recorded. The confirmation stays up, and the
	/// pick with it, so it can be asked for again.
	fn fail(&mut self, message: String) {
		if self.stage == SearchStage::Confirm {
			self.error = Some(message);
		}
	}

	/// The search's rows for a viewport `area_width` by `area_height`, centred the way the
	/// offers are. One form only: the rows are cut to the width where the window is narrow.
	fn render_lines(&self, area_width: u16, area_height: u16) -> Vec<Line<'static>> {
		let width = usize::from(area_width);
		let mut lines: Vec<Line<'static>> = Vec::new();
		match self.stage {
			SearchStage::Typing => {
				lines.push(Line::from(bright(SEARCH_HEADING)));
				lines.push(Line::default());
				for note in SEARCH_NOTES {
					lines.push(Line::from(muted(note)));
				}
				lines.push(Line::default());
				// The words, and the cursor after them, in the accent as the key's dots are.
				let mut input = String::from("› ");
				input.push_str(&self.query);
				input.push('▏');
				lines.push(Line::from(accent(input)));
			}
			SearchStage::Waiting => {
				lines.push(Line::from(accent(self.waiting())));
			}
			SearchStage::Failed => {
				let message = self.message.as_deref().unwrap_or("…");
				lines.push(Line::from(err(format!("× {message}"))));
			}
			SearchStage::Results if self.hits.is_empty() => {
				lines.push(Line::from(bright(format!(
					"Nothing was offered for “{}”.",
					self.query
				))));
				lines.push(Line::default());
				if let Some(message) = &self.message {
					lines.push(Line::from(body(message.clone())));
				}
			}
			SearchStage::Results => {
				lines.push(Line::from(bright(format!(
					"{} models from Hugging Face, mixture-of-experts first",
					self.hits.len()
				))));
				lines.push(Line::default());
				let title_w = self
					.hits
					.iter()
					.map(|hit| hit.title.chars().count())
					.max()
					.unwrap_or(0);
				for (index, hit) in self.hits.iter().enumerate() {
					// A mixture-of-experts model carries the diamond, whatever row it is on;
					// the cursor row is the accent's, as an offer's is.
					let mut row = Vec::new();
					if hit.moe {
						row.push(accent("◆ "));
					} else {
						row.push(Span::raw("  "));
					}
					let title = format!("{:<width$}", hit.title, width = title_w);
					row.push(if index == self.cursor {
						accent(title)
					} else {
						body(title)
					});
					row.push(dim(format!("  {}", hit.note)));
					lines.push(Line::from(row));
				}
			}
			SearchStage::Quants | SearchStage::Confirm => {
				let Some(hit) = self.hits.get(self.hit) else {
					// These stages are only ever reached with a hit the results showed, so
					// this cannot happen; an empty screen keeps it harmless all the same.
					return Vec::new();
				};
				if self.stage == SearchStage::Quants {
					lines.push(Line::from(bright(format!(
						"{}, by quantisation:",
						hit.title
					))));
					lines.push(Line::default());
					for (index, quant) in hit.quants.iter().enumerate() {
						let note = if index == self.quant {
							accent(quant.note.clone())
						} else {
							body(quant.note.clone())
						};
						lines.push(Line::from(vec![Span::raw("  "), note]));
					}
				} else {
					let Some(quant) = hit.quants.get(self.quant) else {
						return Vec::new();
					};
					lines.push(Line::from(bright(quant.heading.clone())));
					lines.push(Line::default());
					for row in &quant.confirm {
						lines.push(Line::from(muted(row.clone())));
					}
					lines.push(Line::default());
					lines.push(Line::from(muted(SEARCH_PIN)));
					if let Some(error) = &self.error {
						lines.push(Line::default());
						lines.push(Line::from(err(error.clone())));
					}
				}
			}
		}
		lines.push(Line::default());
		lines.push(Line::from(dim(self.keys())));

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

	/// The row that says the search is out: what it is looking for.
	fn waiting(&self) -> String {
		if self.query.is_empty() {
			"Asking huggingface.co for the popular models…".to_string()
		} else {
			format!("Searching huggingface.co for “{}”…", self.query)
		}
	}

	/// The keys, as the user reads them, one row for the stage.
	fn keys(&self) -> &'static str {
		match self.stage {
			SearchStage::Typing => {
				"↵ search · with nothing typed, the popular ones · esc back"
			}
			SearchStage::Waiting | SearchStage::Failed => "esc back",
			SearchStage::Results if self.hits.is_empty() => "esc back",
			SearchStage::Results => "↑↓ move · ↵ choose a quantisation · esc back",
			SearchStage::Quants => "↑↓ move · ↵ this one · esc back",
			SearchStage::Confirm => "↵ install · esc back",
		}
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
