use super::*;

fn key(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
	KeyEvent::new(code, modifiers)
}

/// The offers as a first run makes them: four chat models, one choice of which the first is
/// ticked, then the model that reads pictures and the one that draws.
fn offers() -> Vec<Offer> {
	vec![
		Offer {
			id: "lfm2.5-1.2b-instruct".to_string(),
			title: "LFM2.5-1.2B-Instruct".to_string(),
			bytes: 730_895_168,
			blurb: "1.2B · answers with no key".to_string(),
			exclusive: true,
			ticked: true,
		},
		Offer {
			id: "qwen3-1.7b".to_string(),
			title: "Qwen3-1.7B".to_string(),
			bytes: 1_107_409_472,
			blurb: "1.7B · answers with no key".to_string(),
			exclusive: true,
			ticked: false,
		},
		Offer {
			id: "llama-3.2-3b-instruct".to_string(),
			title: "Llama-3.2-3B-Instruct".to_string(),
			bytes: 2_019_377_696,
			blurb: "3B · answers with no key".to_string(),
			exclusive: true,
			ticked: false,
		},
		Offer {
			id: "qwen3-4b".to_string(),
			title: "Qwen3-4B".to_string(),
			bytes: 2_497_280_256,
			blurb: "4B · answers with no key".to_string(),
			exclusive: true,
			ticked: false,
		},
		Offer {
			id: "lfm2.5-vl-450m".to_string(),
			title: "LFM2.5-VL-450M".to_string(),
			bytes: 902_225_610,
			blurb: "reads pictures".to_string(),
			exclusive: false,
			ticked: true,
		},
		Offer {
			id: "sd-turbo".to_string(),
			title: "SD-Turbo".to_string(),
			bytes: 2_580_060_470,
			blurb: "draws pictures".to_string(),
			exclusive: false,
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

/// The screen with the key prompt up and `text` typed into it.
fn typing(text: &str) -> FirstRun {
	let mut first = screen();
	first.key(key(KeyCode::Char('a'), KeyModifiers::NONE));
	for c in text.chars() {
		assert_eq!(first.key(key(KeyCode::Char(c), KeyModifiers::NONE)), None);
	}
	first
}

#[test]
fn one_chat_model_and_the_vision_model_start_ticked_and_drawing_does_not() {
	let first = screen();
	assert_eq!(first.ticked, vec![true, false, false, false, true, false]);

	let lines = drawn(&first.render_lines(80, 24));
	assert!(lines.iter().any(|l| l.contains("● LFM2.5-1.2B-Instruct")));
	assert!(lines.iter().any(|l| l.contains("○ Qwen3-1.7B")));
	assert!(lines.iter().any(|l| l.contains("○ Llama-3.2-3B-Instruct")));
	assert!(lines.iter().any(|l| l.contains("○ Qwen3-4B")));
	assert!(lines.iter().any(|l| l.contains("● LFM2.5-VL-450M")));
	assert!(lines.iter().any(|l| l.contains("○ SD-Turbo")));
}

#[test]
fn the_cursor_moves_and_wraps() {
	let mut first = screen();
	first.key(key(KeyCode::Down, KeyModifiers::NONE));
	assert_eq!(first.cursor, 1);
	first.key(key(KeyCode::Char('j'), KeyModifiers::NONE));
	assert_eq!(first.cursor, 2);
	first.key(key(KeyCode::Down, KeyModifiers::NONE));
	assert_eq!(first.cursor, 3);
	first.key(key(KeyCode::Down, KeyModifiers::NONE));
	assert_eq!(first.cursor, 4);
	first.key(key(KeyCode::Down, KeyModifiers::NONE));
	assert_eq!(first.cursor, 5);
	first.key(key(KeyCode::Down, KeyModifiers::NONE));
	assert_eq!(first.cursor, 0);
	first.key(key(KeyCode::Up, KeyModifiers::NONE));
	assert_eq!(first.cursor, 5);
	first.key(key(KeyCode::Char('k'), KeyModifiers::NONE));
	assert_eq!(first.cursor, 4);
}

#[test]
fn space_ticks_and_unticks_the_offer_under_the_cursor() {
	let mut first = screen();
	// The model that reads pictures can leave and come back.
	first.key(key(KeyCode::Down, KeyModifiers::NONE));
	first.key(key(KeyCode::Down, KeyModifiers::NONE));
	first.key(key(KeyCode::Down, KeyModifiers::NONE));
	first.key(key(KeyCode::Down, KeyModifiers::NONE));
	first.key(key(KeyCode::Char(' '), KeyModifiers::NONE));
	assert_eq!(first.ticked, vec![true, false, false, false, false, false]);
	first.key(key(KeyCode::Char(' '), KeyModifiers::NONE));
	assert_eq!(first.ticked, vec![true, false, false, false, true, false]);
	// And the one that draws can join them.
	first.key(key(KeyCode::Down, KeyModifiers::NONE));
	first.key(key(KeyCode::Char(' '), KeyModifiers::NONE));
	assert_eq!(first.ticked, vec![true, false, false, false, true, true]);
}

#[test]
fn one_chat_model_is_always_ticked_and_ticking_another_switches_to_it() {
	let mut first = screen();
	// The chat model that answers cannot be unticked.
	first.key(key(KeyCode::Char(' '), KeyModifiers::NONE));
	assert_eq!(first.ticked, vec![true, false, false, false, true, false]);
	// Ticking another chat model fetches that one instead, and it is the one that answers.
	first.key(key(KeyCode::Down, KeyModifiers::NONE));
	first.key(key(KeyCode::Char(' '), KeyModifiers::NONE));
	assert_eq!(first.ticked, vec![false, true, false, false, true, false]);
	first.key(key(KeyCode::Down, KeyModifiers::NONE));
	first.key(key(KeyCode::Char(' '), KeyModifiers::NONE));
	assert_eq!(first.ticked, vec![false, false, true, false, true, false]);
	// The one that is ticked now cannot be unticked either.
	first.key(key(KeyCode::Char(' '), KeyModifiers::NONE));
	assert_eq!(first.ticked, vec![false, false, true, false, true, false]);
}

#[test]
fn enter_returns_the_ticked_ids_in_offer_order() {
	let mut first = screen();
	// The model that reads pictures leaves; the one that draws joins the chat model.
	first.key(key(KeyCode::Down, KeyModifiers::NONE));
	first.key(key(KeyCode::Down, KeyModifiers::NONE));
	first.key(key(KeyCode::Down, KeyModifiers::NONE));
	first.key(key(KeyCode::Down, KeyModifiers::NONE));
	first.key(key(KeyCode::Char(' '), KeyModifiers::NONE));
	first.key(key(KeyCode::Down, KeyModifiers::NONE));
	first.key(key(KeyCode::Char(' '), KeyModifiers::NONE));
	assert_eq!(
		first.key(key(KeyCode::Enter, KeyModifiers::NONE)),
		Some(FirstRunAnswer::Fetch(vec![
			"lfm2.5-1.2b-instruct".to_string(),
			"sd-turbo".to_string(),
		]))
	);
}

#[test]
fn enter_with_nothing_ticked_and_escape_are_not_now() {
	// No chat model among them, so nothing stays ticked.
	let mut nothing = FirstRun::new(vec![offers()[4].clone(), offers()[5].clone()]);
	assert_eq!(
		nothing.key(key(KeyCode::Char(' '), KeyModifiers::NONE)), // the first of these leaves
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
	assert_eq!(first.ticked, vec![true, false, false, false, true, false]);
	assert_eq!(first.cursor, 0);
}

#[test]
fn a_adds_an_api_key_and_enter_answers_with_it() {
	let mut first = typing("sk-abc123");
	assert_eq!(
		first.key(key(KeyCode::Enter, KeyModifiers::NONE)),
		Some(FirstRunAnswer::Key("sk-abc123".to_string()))
	);
}

#[test]
fn a_paste_is_the_key_too() {
	let mut first = screen();
	first.key(key(KeyCode::Char('a'), KeyModifiers::NONE));
	first.paste("sk-pasted\n");
	assert_eq!(
		first.key(key(KeyCode::Enter, KeyModifiers::NONE)),
		Some(FirstRunAnswer::Key("sk-pasted".to_string()))
	);
}

#[test]
fn the_key_screen_never_shows_the_key_and_no_key_ticks_an_offer() {
	let mut first = typing("sk-abc123");
	// Space and the arrows belong to the offers, and are not the key's while it is being typed.
	first.key(key(KeyCode::Char(' '), KeyModifiers::NONE));
	first.key(key(KeyCode::Down, KeyModifiers::NONE));
	assert_eq!(first.ticked, vec![true, false, false, false, true, false]);
	assert_eq!(first.cursor, 0);
	let lines = drawn(&first.render_lines(80, 24));
	assert!(lines.iter().all(|l| !l.contains("sk-abc")), "{lines:?}");
	assert!(lines.iter().any(|l| l.contains('•')));
	assert!(lines.iter().any(|l| l.contains("Paste an API key")));
}

#[test]
fn escape_or_an_empty_key_goes_back_to_the_offers() {
	let mut escaped = typing("sk-abc");
	assert_eq!(escaped.key(key(KeyCode::Esc, KeyModifiers::NONE)), None);
	assert!(matches!(escaped.view, View::Offers));
	// The offers are as they were, and still answer.
	assert_eq!(
		escaped.key(key(KeyCode::Enter, KeyModifiers::NONE)),
		Some(FirstRunAnswer::Fetch(vec![
			"lfm2.5-1.2b-instruct".to_string(),
			"lfm2.5-vl-450m".to_string(),
		]))
	);

	let mut empty = screen();
	empty.key(key(KeyCode::Char('a'), KeyModifiers::NONE));
	assert_eq!(empty.key(key(KeyCode::Enter, KeyModifiers::NONE)), None);
	assert!(matches!(empty.view, View::Offers));
}

#[test]
fn a_key_that_could_not_be_saved_is_said_and_the_screen_stays() {
	let mut first = typing("sk-abc");
	first.fail("the file would not take it".to_string());
	let lines = drawn(&first.render_lines(80, 24));
	assert!(
		lines
			.iter()
			.any(|l| l.contains("the file would not take it")),
		"{lines:?}"
	);
	// Still the key screen: the key is still typed, and can still be answered with.
	assert_eq!(
		first.key(key(KeyCode::Enter, KeyModifiers::NONE)),
		Some(FirstRunAnswer::Key("sk-abc".to_string()))
	);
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
			for line in typing("sk-abc").render_lines(width, height) {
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
	// Centred on the widest row, not flush to the left.
	assert!(heading.starts_with(' '), "{heading:?}");
	assert!(!heading.starts_with("  ") || heading.len() > 2);
	assert!(wide.iter().any(|l| l.contains("through an API key")));
	assert!(wide.iter().any(|l| l.contains("One chat model is fetched")));
	assert!(wide.iter().any(|l| l.contains("731 MB")));
	assert!(wide.iter().any(|l| l.contains("answers with no key")));
	assert!(wide.iter().any(|l| l.contains("a add an API key")));
	assert!(wide.iter().any(|l| l.contains("esc not now")));

	let compact = drawn(&screen().render_lines(40, 9));
	assert!(compact.iter().any(|l| l.contains(HEADING)));
	assert!(
		compact
			.iter()
			.any(|l| l.contains("● LFM2.5-1.2B-Instruct · 731 MB"))
	);
	assert!(compact.iter().all(|l| !l.contains("answers with no key")));
}
