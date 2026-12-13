use super::*;

fn key(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
	KeyEvent::new(code, modifiers)
}

fn prompt() -> SecretPrompt {
	SecretPrompt::new(
		"Paste an API key.",
		vec!["It is saved to a file.".to_string()],
		"↵ save · esc back",
	)
}

fn typed(text: &str) -> SecretPrompt {
	let mut ask = prompt();
	for c in text.chars() {
		assert_eq!(ask.key(key(KeyCode::Char(c), KeyModifiers::NONE)), None);
	}
	ask
}

fn drawn(lines: &[Line<'static>]) -> Vec<String> {
	lines.iter().map(Line::to_string).collect()
}

#[test]
fn what_is_typed_is_answered_and_nothing_else_is() {
	let mut ask = typed("sk-abc123");
	assert_eq!(ask.len(), 9);
	assert_eq!(
		ask.key(key(KeyCode::Enter, KeyModifiers::NONE)),
		Some(SecretAnswer::Typed("sk-abc123".to_string()))
	);
}

#[test]
fn the_key_is_never_drawn_only_its_dots_are() {
	let ask = typed("sk-abc123");
	for width in [40u16, 80, 120] {
		let lines = drawn(&ask.render_lines(width, 24));
		for line in &lines {
			assert!(!line.contains("sk-abc"), "the key is on screen: {line}");
			assert!(!line.contains("abc123"), "the key is on screen: {line}");
		}
		assert!(
			lines.iter().any(|line| line.contains("•••••••••")),
			"nine dots for nine characters"
		);
	}
}

#[test]
fn a_long_key_draws_no_more_than_the_dots_it_is_allowed() {
	let ask = typed(&"k".repeat(DOTS + 25));
	let lines = drawn(&ask.render_lines(80, 24));
	let dots = lines.iter().find(|line| line.contains('•')).expect("dots");
	assert_eq!(dots.matches('•').count(), DOTS);
	assert!(dots.contains('…'), "{dots}");
}

#[test]
fn escape_control_c_and_enter_with_nothing_typed_all_cancel() {
	for answer in [
		key(KeyCode::Esc, KeyModifiers::NONE),
		key(KeyCode::Char('c'), KeyModifiers::CONTROL),
	] {
		assert_eq!(prompt().key(answer), Some(SecretAnswer::Cancelled));
	}
	assert_eq!(
		prompt().key(key(KeyCode::Enter, KeyModifiers::NONE)),
		Some(SecretAnswer::Cancelled),
		"nothing typed is nothing to save"
	);
	// A key of spaces is nothing either.
	assert_eq!(
		typed("   ").key(key(KeyCode::Enter, KeyModifiers::NONE)),
		Some(SecretAnswer::Cancelled)
	);
}

#[test]
fn backspace_takes_a_character_back_and_a_release_is_ignored() {
	let mut ask = typed("sk-ab");
	assert_eq!(ask.key(key(KeyCode::Backspace, KeyModifiers::NONE)), None);
	assert_eq!(ask.len(), 4);
	let release = KeyEvent::new_with_kind(
		KeyCode::Char('x'),
		KeyModifiers::NONE,
		KeyEventKind::Release,
	);
	assert_eq!(ask.key(release), None);
	assert_eq!(ask.len(), 4);
	assert_eq!(
		ask.key(key(KeyCode::Enter, KeyModifiers::NONE)),
		Some(SecretAnswer::Typed("sk-a".to_string()))
	);
}

#[test]
fn a_paste_is_typed_without_its_newlines_and_stops_at_the_cap() {
	let mut ask = prompt();
	ask.paste("sk-pasted\n");
	assert_eq!(ask.len(), 9);
	assert_eq!(
		ask.key(key(KeyCode::Enter, KeyModifiers::NONE)),
		Some(SecretAnswer::Typed("sk-pasted".to_string()))
	);

	let mut long = prompt();
	long.paste(&"k".repeat(MAX + 50));
	assert_eq!(long.len(), MAX);
}

#[test]
fn a_failure_is_shown_and_goes_when_the_next_key_is_typed() {
	let mut ask = typed("sk-abc");
	ask.fail("the file would not take it".to_string());
	assert!(
		drawn(&ask.render_lines(80, 24))
			.iter()
			.any(|line| line.contains("the file would not take it"))
	);
	ask.key(key(KeyCode::Char('d'), KeyModifiers::NONE));
	assert!(
		drawn(&ask.render_lines(80, 24))
			.iter()
			.all(|line| !line.contains("would not take it"))
	);
}

#[test]
fn every_line_fits_the_width_it_is_drawn_for() {
	let mut ask = typed("sk-abc");
	ask.fail("a rather long sentence that says why the key was not saved".to_string());
	for width in [40u16, 80, 120] {
		for height in [9u16, 24] {
			for line in ask.render_lines(width, height) {
				assert!(
					line.width() <= usize::from(width),
					"{} does not fit {width} columns",
					line
				);
			}
		}
	}
}

#[test]
fn the_prompt_for_a_key_names_the_file_it_is_saved_in() {
	let ask = api_key_prompt("It is used from the next start.");
	let text = drawn(&ask.render_lines(100, 24)).join("\n");
	assert!(text.contains("config.toml"), "{text}");
	assert!(text.contains("It is used from the next start."), "{text}");
}
