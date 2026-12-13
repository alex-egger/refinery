use super::*;

fn key(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
	KeyEvent::new(code, modifiers)
}

fn type_keys(c: &mut Composer, seq: &str) {
	for ch in seq.chars() {
		c.handle_key(key(KeyCode::Char(ch), KeyModifiers::NONE));
	}
}

#[test]
fn handles_utf8_editing_word_deletion_and_multiline_navigation() {
	let mut c = Composer::default();
	c.insert_paste("hello café\nsecond_line");
	assert_eq!(c.mode(), VimMode::Insert);

	c.handle_key(key(KeyCode::Char('w'), KeyModifiers::CONTROL));
	assert_eq!(c.text, "hello café\nsecond_");

	c.handle_key(key(KeyCode::Up, KeyModifiers::NONE));
	c.handle_key(key(KeyCode::End, KeyModifiers::NONE));
	c.handle_key(key(KeyCode::Backspace, KeyModifiers::NONE));
	assert_eq!(c.text, "hello caf\nsecond_");
}

#[test]
fn vim_normal_motions_operators_yank_paste_and_undo_redo_work() {
	let mut c = Composer::default();
	c.insert_paste("alpha beta gamma\nsecond line");

	assert_eq!(
		c.handle_key(key(KeyCode::Esc, KeyModifiers::NONE)),
		ComposerAction::None
	);
	assert_eq!(c.mode(), VimMode::Normal);

	type_keys(&mut c, "ggdw");
	assert_eq!(c.text, "beta gamma\nsecond line");

	type_keys(&mut c, "cwBETA");
	c.handle_key(key(KeyCode::Esc, KeyModifiers::NONE));
	assert_eq!(c.text, "BETA gamma\nsecond line");

	type_keys(&mut c, "u");
	assert_eq!(c.text, "beta gamma\nsecond line");
	c.handle_key(key(KeyCode::Char('r'), KeyModifiers::CONTROL));
	assert_eq!(c.text, "BETA gamma\nsecond line");

	type_keys(&mut c, "yyp");
	assert_eq!(c.text, "BETA gamma\nBETA gamma\nsecond line");

	type_keys(&mut c, "gg2dd");
	assert_eq!(c.text, "second line");

	type_keys(&mut c, "0flrL");
	assert_eq!(c.text, "second Line");
}

#[test]
fn vim_ex_command_mode_runs_commands_without_losing_draft() {
	let mut c = Composer::default();
	c.insert_paste("unsent multiline\nprompt draft");
	c.handle_key(key(KeyCode::Esc, KeyModifiers::NONE));

	type_keys(&mut c, ":tools");
	assert_eq!(c.mode(), VimMode::Command);
	let action = c.handle_key(key(KeyCode::Enter, KeyModifiers::NONE));
	assert_eq!(action, ComposerAction::Command("/tools".to_string()));
	assert_eq!(c.text, "unsent multiline\nprompt draft");
	assert_eq!(c.mode(), VimMode::Normal);
}

#[test]
fn vim_tab_commands_take_abbreviations_and_counts() {
	let command = |raw: &str| ComposerAction::Command(raw.to_string());
	let ex = |line: &str| {
		let mut c = Composer::default();
		c.handle_key(key(KeyCode::Esc, KeyModifiers::NONE));
		type_keys(&mut c, &format!(":{line}"));
		c.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
	};
	assert_eq!(ex("tabe research"), command("/tabnew research"));
	assert_eq!(ex("tabn"), command("/tabnext"));
	assert_eq!(ex("tabnext 2"), command("/tabnext 2"));
	assert_eq!(ex("tabN"), command("/tabprev"));
	assert_eq!(ex("tabp 2"), command("/tabprev 2"));
	assert_eq!(ex("tabl"), command("/tablast"));
	assert_eq!(ex("tabr"), command("/tabfirst"));
	assert_eq!(ex("tabc 3"), command("/tabclose 3"));

	// `2gt` is the second tab and `2gT` two tabs back, as in vim.
	let normal = |keys: &str| {
		let mut c = Composer::default();
		c.handle_key(key(KeyCode::Esc, KeyModifiers::NONE));
		let (count, chord) = keys.split_at(keys.len() - 1);
		type_keys(&mut c, count);
		c.handle_key(key(
			KeyCode::Char(chord.chars().next().unwrap()),
			KeyModifiers::NONE,
		))
	};
	assert_eq!(normal("gt"), command("/tabnext"));
	assert_eq!(normal("gT"), command("/tabprev"));
	assert_eq!(normal("2gt"), command("/tabnext 2"));
	assert_eq!(normal("3gT"), command("/tabprev 3"));
}

#[test]
fn history_stashes_and_restores_unsent_draft() {
	let mut c = Composer::default();
	c.insert_paste("first prompt");
	assert_eq!(
		c.handle_key(key(KeyCode::Enter, KeyModifiers::NONE)),
		ComposerAction::Submit("first prompt".to_string())
	);

	c.insert_paste("work in progress");
	c.handle_key(key(KeyCode::Up, KeyModifiers::NONE));
	assert_eq!(c.text, "first prompt");

	c.handle_key(key(KeyCode::Down, KeyModifiers::NONE));
	assert_eq!(c.text, "work in progress");
}
