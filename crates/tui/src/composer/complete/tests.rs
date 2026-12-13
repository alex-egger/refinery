use std::sync::Arc;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::text::Line;

use super::super::VimMode;
use super::*;
use crate::mentions::PathEntry;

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
