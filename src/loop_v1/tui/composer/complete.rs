//! `@` for a file or directory, and `$ ` for a command of the user's own: the list the composer
//! offers while they are typed, and what a chosen one puts in the draft.

use std::sync::Arc;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{
	style::{Modifier, Style},
	text::{Line, Span},
};

use crate::loop_v1::{
	mentions::{PathIndex, is_path_char, starts_a_word},
	tui::{
		chrome::{clip_spans, mode_hints},
		composer::{Composer, ComposerAction},
		theme::{BRAND_CYAN, TEXT_BRIGHT, TEXT_DIM},
	},
};

/// How many entries the list shows.
const MAX_ITEMS: usize = 8;

/// Where the list gets its entries. The host hands them over: the files of the workspace, and
/// the last commands run in the session.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Sources {
	pub paths: Arc<PathIndex>,
	/// Whether the workspace has been walked yet. Until then the list says it is being read.
	pub loaded: bool,
	/// Newest last.
	pub commands: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
	Path,
	Command,
	/// A slash command: the first word of the draft, while it is still one word.
	Slash,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Item {
	/// What goes in the draft where the query is.
	insert: String,
	/// How it reads in the list.
	label: String,
	/// A directory: choosing it keeps the list open for what is in it.
	dir: bool,
}

/// The open list: where the query is in the draft, and what answers it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Completion {
	/// Where the query starts: after the `@`, or after the `$ `.
	anchor: usize,
	query: String,
	items: Vec<Item>,
	selected: usize,
}

/// The keys that apply while the list is open.
const HINTS: [(&str, &str); 3] = [("tab", "complete"), ("↑↓", "choose"), ("esc", "close")];

/// What is being typed at the cursor: `@query` at the start of a word, or `$ query` as the
/// first thing in the draft.
fn scan(text: &str, cursor: usize) -> Option<(Kind, usize, &str)> {
	if let Some(rest) = text.strip_prefix("$ ") {
		let line_end = rest.find('\n').map_or(text.len(), |at| at + 2);
		if cursor <= line_end {
			return Some((Kind::Command, 2, &text[2..cursor]));
		}
	}
	// A slash command is the first word of the draft, and only while it is still one word.
	if text.starts_with('/') {
		let end = text.find(char::is_whitespace).unwrap_or(text.len());
		if cursor <= end {
			return Some((Kind::Slash, 0, &text[..cursor]));
		}
	}
	let before = &text[..cursor];
	let run_start = before
		.char_indices()
		.rev()
		.find(|(_, ch)| !is_path_char(*ch))
		.map(|(at, ch)| at + ch.len_utf8())
		.unwrap_or(0);
	let at = run_start.checked_sub(1)?;
	(text.as_bytes()[at] == b'@' && starts_a_word(text, at)).then_some((
		Kind::Path,
		run_start,
		&text[run_start..cursor],
	))
}

enum Decision {
	Up,
	Down,
	Close,
	/// `Tab` always takes the entry; Enter only takes an entry that finishes what was typed.
	Accept,
	NotMine,
}

impl Composer {
	/// Whether the list of paths or commands is open over the draft.
	pub(crate) fn completion_open(&self) -> bool {
		self.completion.is_some()
	}

	pub(crate) fn set_sources(&mut self, sources: Arc<Sources>) {
		self.sources = sources;
		self.rescan();
	}

	/// The keys that apply right now: the list's while it is open, the mode's otherwise.
	pub(crate) fn hints(&self) -> &'static [(&'static str, &'static str)] {
		if self.completion.is_some() {
			&HINTS
		} else {
			mode_hints(self.mode)
		}
	}

	/// The list above the input box, one row an entry, when it is open.
	pub(crate) fn completion_lines(&self, width: u16) -> Option<Vec<Line<'static>>> {
		let completion = self.completion.as_ref()?;
		if completion.items.is_empty() {
			return Some(vec![clip_spans(
				vec![Span::styled(
					"reading the workspace…",
					Style::default().fg(TEXT_DIM),
				)],
				width,
			)]);
		}
		let rows: Vec<Line<'static>> = completion
			.items
			.iter()
			.enumerate()
			.map(|(idx, item)| {
				let chosen = idx == completion.selected;
				let style = if chosen {
					Style::default()
						.fg(TEXT_BRIGHT)
						.add_modifier(Modifier::BOLD)
				} else {
					Style::default().fg(TEXT_DIM)
				};
				clip_spans(
					vec![
						Span::styled(
							if chosen { "▸ " } else { "  " },
							Style::default().fg(BRAND_CYAN),
						),
						Span::styled(item.label.clone(), style),
					],
					width,
				)
			})
			.collect();
		Some(rows)
	}

	/// Look again at what is being typed, and open or close the list for it.
	pub(super) fn rescan(&mut self) {
		let Some((kind, anchor, query)) = scan(&self.text, self.cursor) else {
			self.completion = None;
			return;
		};
		let items: Vec<Item> = match kind {
			Kind::Path => self
				.sources
				.paths
				.complete(query, MAX_ITEMS)
				.into_iter()
				.map(|entry| {
					let insert = if entry.dir {
						format!("{}/", entry.path)
					} else {
						entry.path
					};
					Item {
						label: format!("@{insert}"),
						insert,
						dir: entry.dir,
					}
				})
				.collect(),
			Kind::Slash => crate::loop_v1::command_table::search(query)
				.into_iter()
				.take(MAX_ITEMS)
				.map(|spec| Item {
					label: format!("{} — {}", spec.label(), spec.summary),
					insert: spec.name.to_string(),
					dir: false,
				})
				.collect(),
			Kind::Command => self
				.sources
				.commands
				.iter()
				.rev()
				.filter(|command| starts_ignoring_case(command, query))
				.take(MAX_ITEMS)
				.map(|command| Item {
					label: format!("$ {command}"),
					insert: command.clone(),
					dir: false,
				})
				.collect(),
		};
		// The list opens only for what it has to offer, except for a path before the
		// workspace has been read, when it says so instead.
		if items.is_empty()
			&& (kind == Kind::Command || kind == Kind::Slash || self.sources.loaded)
		{
			self.completion = None;
			return;
		}
		self.completion = Some(Completion {
			anchor,
			query: query.to_string(),
			items,
			selected: 0,
		});
	}

	/// A key while the list is open: `None` when the list does not take it.
	pub(super) fn handle_completion_key(&mut self, key: KeyEvent) -> Option<ComposerAction> {
		let completion = self.completion.as_mut()?;
		let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
		let count = completion.items.len();
		let mut move_selection = |step: isize| {
			if count > 0 {
				completion.selected =
					(completion.selected as isize + step).rem_euclid(count as isize) as usize;
			}
		};
		let decision = match key.code {
			KeyCode::Up => {
				move_selection(-1);
				Decision::Up
			}
			KeyCode::Down => {
				move_selection(1);
				Decision::Down
			}
			KeyCode::Char('p') if ctrl => {
				move_selection(-1);
				Decision::Up
			}
			KeyCode::Char('n') if ctrl => {
				move_selection(1);
				Decision::Down
			}
			KeyCode::Esc => Decision::Close,
			KeyCode::Char('[') if ctrl => Decision::Close,
			KeyCode::Tab => Decision::Accept,
			// Enter sends the prompt when the entry chosen is what was typed already, or
			// when there is nothing to choose yet.
			KeyCode::Enter
				if completion
					.items
					.get(completion.selected)
					.is_none_or(|item| item.insert == completion.query) =>
			{
				Decision::NotMine
			}
			KeyCode::Enter => Decision::Accept,
			_ => Decision::NotMine,
		};
		match decision {
			Decision::NotMine => None,
			Decision::Up | Decision::Down => Some(ComposerAction::None),
			Decision::Close => {
				self.completion = None;
				Some(ComposerAction::None)
			}
			Decision::Accept => {
				self.apply_completion();
				Some(ComposerAction::None)
			}
		}
	}

	/// Put the entry chosen where the query is. A directory keeps the list open for what is in
	/// it; anything else gets a space after it and the list closes.
	fn apply_completion(&mut self) {
		let Some(completion) = self.completion.take() else {
			return;
		};
		let Some(item) = completion.items.get(completion.selected).cloned() else {
			return;
		};
		self.push_undo();
		self.text
			.replace_range(completion.anchor..self.cursor, &item.insert);
		self.cursor = completion.anchor + item.insert.len();
		if item.dir {
			self.rescan();
		} else {
			self.insert_char(' ');
			self.completion = None;
		}
	}
}

fn starts_ignoring_case(text: &str, prefix: &str) -> bool {
	text.len() >= prefix.len() && text[..prefix.len()].eq_ignore_ascii_case(prefix)
}

#[cfg(test)]
mod tests {
	use std::sync::Arc;

	use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
	use ratatui::text::Line;

	use super::super::VimMode;
	use super::*;
	use crate::loop_v1::mentions::PathEntry;

	fn key(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
		KeyEvent::new(code, modifiers)
	}

	fn plain(code: KeyCode) -> KeyEvent {
		key(code, KeyModifiers::NONE)
	}

	fn sources(paths: &[(&str, bool)], commands: &[&str]) -> Arc<Sources> {
		Arc::new(Sources {
			paths: Arc::new(PathIndex {
				entries: paths
					.iter()
					.map(|(path, dir)| PathEntry {
						path: path.to_string(),
						dir: *dir,
					})
					.collect(),
			}),
			loaded: true,
			commands: commands.iter().map(|command| command.to_string()).collect(),
		})
	}

	fn type_keys(c: &mut Composer, text: &str) {
		for ch in text.chars() {
			c.handle_key(plain(KeyCode::Char(ch)));
		}
	}

	fn labels(c: &Composer) -> Vec<String> {
		c.completion_lines(80)
			.unwrap()
			.iter()
			.map(|line| line.to_string().trim_end().to_string())
			.collect()
	}

	#[test]
	fn an_at_sign_at_the_start_of_a_word_opens_the_list_and_tab_fills_in_a_path() {
		let mut c = Composer::default();
		c.set_sources(sources(
			&[
				("docs", true),
				("docs/TUI.md", false),
				("src", true),
				("src/tui", true),
				("src/tui/chrome.rs", false),
			],
			&[],
		));
		type_keys(&mut c, "why does @src/tu");
		assert!(c.completion_open());
		assert_eq!(labels(&c), ["▸ @src/tui/"]);

		// A directory keeps the list open for what is in it.
		c.handle_key(plain(KeyCode::Tab));
		assert_eq!(c.text, "why does @src/tui/");
		assert_eq!(labels(&c), ["▸ @src/tui/chrome.rs"]);

		c.handle_key(plain(KeyCode::Tab));
		assert_eq!(c.text, "why does @src/tui/chrome.rs ");
		assert!(!c.completion_open());
	}

	#[test]
	fn the_list_moves_with_the_arrow_keys_and_esc_closes_it() {
		let mut c = Composer::default();
		c.set_sources(sources(&[("a.rs", false), ("b.rs", false)], &[]));
		type_keys(&mut c, "@");
		assert_eq!(labels(&c), ["▸ @a.rs", "  @b.rs"]);
		c.handle_key(plain(KeyCode::Down));
		assert_eq!(labels(&c), ["  @a.rs", "▸ @b.rs"]);
		c.handle_key(key(KeyCode::Char('p'), KeyModifiers::CONTROL));
		assert_eq!(labels(&c), ["▸ @a.rs", "  @b.rs"]);
		c.handle_key(key(KeyCode::Char('n'), KeyModifiers::CONTROL));
		assert_eq!(labels(&c), ["  @a.rs", "▸ @b.rs"]);

		c.handle_key(plain(KeyCode::Esc));
		assert!(!c.completion_open());
		assert_eq!(
			c.mode(),
			VimMode::Insert,
			"esc closes the list and nothing else"
		);
		assert_eq!(c.text, "@");

		// Typing on opens it again for whatever answers, and nothing answers this.
		type_keys(&mut c, "z");
		assert!(!c.completion_open());
		c.clear();
		type_keys(&mut c, "mail me@here");
		assert!(!c.completion_open());
	}

	#[test]
	fn enter_sends_what_is_typed_rather_than_repeating_it() {
		let mut c = Composer::default();
		c.set_sources(sources(&[("a.rs", false)], &[]));
		type_keys(&mut c, "@a.rs");
		assert!(c.completion_open());
		assert_eq!(
			c.handle_key(plain(KeyCode::Enter)),
			ComposerAction::Submit("@a.rs".to_string())
		);

		c.set_sources(sources(&[("a.rs", false)], &[]));
		type_keys(&mut c, "@a");
		assert_eq!(
			c.handle_key(plain(KeyCode::Enter)),
			ComposerAction::None,
			"enter finishes it first"
		);
		assert_eq!(c.text, "@a.rs ");
	}

	#[test]
	fn a_dollar_at_the_very_start_offers_the_last_commands() {
		let mut c = Composer::default();
		c.set_sources(sources(&[], &["ls", "cargo test", "git status"]));
		type_keys(&mut c, "$ c");
		assert_eq!(labels(&c), ["▸ $ cargo test"]);
		c.handle_key(plain(KeyCode::Tab));
		assert_eq!(c.text, "$ cargo test ");
		assert!(!c.completion_open());

		c.clear();
		type_keys(&mut c, "$ ");
		assert_eq!(
			labels(&c),
			["▸ $ git status", "  $ cargo test", "  $ ls"],
			"newest first"
		);
		c.handle_key(plain(KeyCode::Down));
		c.handle_key(plain(KeyCode::Enter));
		assert_eq!(c.text, "$ cargo test ");

		// It is a command only as the first thing typed.
		c.clear();
		type_keys(&mut c, "costs $ ");
		assert!(!c.completion_open());
		c.clear();
		type_keys(&mut c, "$100 ");
		assert!(!c.completion_open());
	}

	#[test]
	fn a_slash_at_the_start_offers_the_commands_that_answer_it() {
		let mut c = Composer::default();
		c.set_sources(sources(&[], &[]));
		type_keys(&mut c, "/mod");
		assert!(c.completion_open());
		let rows = labels(&c);
		assert_eq!(
			rows[0],
			"▸ /model [<id>] — the models this key can reach, or switch live"
		);
		assert!(
			rows.len() > 1,
			"a summary that says `model` answers it too: {rows:?}"
		);
		c.handle_key(plain(KeyCode::Tab));
		assert_eq!(c.text, "/model ");
		assert!(!c.completion_open());

		// What was typed is already the command: Enter sends it rather than repeating it.
		c.clear();
		type_keys(&mut c, "/model");
		assert_eq!(
			c.handle_key(plain(KeyCode::Enter)),
			ComposerAction::Submit("/model".to_string())
		);

		// A slash is a command only as the first thing typed, and only while it is one word.
		c.clear();
		type_keys(&mut c, "what does /model do");
		assert!(!c.completion_open());
		c.clear();
		type_keys(&mut c, "/model x");
		assert!(!c.completion_open());
	}

	#[test]
	fn before_the_workspace_is_read_the_list_says_so() {
		let mut c = Composer::default();
		c.set_sources(Arc::new(Sources::default()));
		type_keys(&mut c, "@ze");
		assert_eq!(labels(&c), ["reading the workspace…"]);
		c.set_sources(sources(&[("README.md", false)], &[]));
		assert!(
			!c.completion_open(),
			"nothing answers it once the files are known"
		);
	}

	#[test]
	fn leaving_insert_mode_closes_the_list_and_the_hints_follow_it() {
		let mut c = Composer::default();
		c.set_sources(sources(&[("a.rs", false)], &[]));
		type_keys(&mut c, "@");
		assert_eq!(c.hints(), HINTS);
		c.handle_key(key(KeyCode::Char('j'), KeyModifiers::CONTROL));
		assert!(!c.completion_open());
		assert_eq!(c.hints(), mode_hints(VimMode::Insert));
		assert!(c.completion_lines(80).is_none());

		// A row is cut where the terminal ends.
		type_keys(&mut c, "@");
		let rows: Vec<Line> = c.completion_lines(6).unwrap();
		assert_eq!(rows[0].width(), 6);
	}
}
