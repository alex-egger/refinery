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
