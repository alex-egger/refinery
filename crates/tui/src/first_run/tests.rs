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
	let screens = [
		("offers", screen()),
		(
			"offers with the machine line",
			screen().on(Some(machine_line())),
		),
		("key", typing("sk-abc")),
	];
	for width in [40u16, 80, 120] {
		for height in [9u16, 24] {
			for (stage, first) in &screens {
				for line in first.render_lines(width, height) {
					let text = line.to_string();
					assert!(
						line.width() <= usize::from(width),
						"{stage}: {text} does not fit {width} columns",
					);
				}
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
	assert!(wide.iter().any(|l| {
		l.contains("s search Hugging Face · a add an API key instead · esc not now")
	}));

	let compact = drawn(&screen().render_lines(40, 9));
	assert!(compact.iter().any(|l| l.contains(HEADING)));
	assert!(
		compact
			.iter()
			.any(|l| l.contains("● LFM2.5-1.2B-Instruct · 731 MB"))
	);
	assert!(compact.iter().all(|l| !l.contains("answers with no key")));
}

/// The line about a machine, as the loop reads it.
fn machine_line() -> String {
	"this machine: 62 GB of memory · 2.4 TB free · comfortable up to about 20 GB".to_string()
}

/// The screen's rows as the user reads them, at the working width.
fn shown(first: &FirstRun) -> Vec<String> {
	drawn(&first.render_lines(80, 24))
}

/// One hit of the search: a mixture-of-experts one when `moe`, each with two quantisations.
fn hit(moe: bool) -> SearchHit {
	let model = if moe { "Qwen3-30B-A3B" } else { "Plain-7B" };
	SearchHit {
		repo: format!("Qwen/{model}-GGUF"),
		title: format!("{model}-GGUF"),
		note: if moe {
			"17.3 GB · 30B in 3B active · comfortable · Qwen · 1.2M downloads".to_string()
		} else {
			"4.1 GB · 7B · Qwen · 40k downloads".to_string()
		},
		moe,
		quants: vec![quant(model, "Q4_K_M"), quant(model, "Q8_0")],
	}
}

/// One quantisation, with the heading the loop builds from the file.
fn quant(model: &str, name: &str) -> SearchQuant {
	SearchQuant {
		file: format!("{model}-{name}.gguf"),
		note: format!("{name} · 17.3 GB · comfortable"),
		heading: format!("Install {model} ({name})?"),
		confirm: vec![
			"by Qwen · Apache-2.0 · 1.2M downloads".to_string(),
			"pinned to commit 3a1b2c · sha256 9f8e7d".to_string(),
			"17.3 GB · about 20 GB of memory · comfortable".to_string(),
		],
	}
}

/// The screen with the search box up and `query` typed into it.
fn search_typing(query: &str) -> FirstRun {
	let mut first = screen();
	assert_eq!(first.key(key(KeyCode::Char('s'), KeyModifiers::NONE)), None);
	for c in query.chars() {
		assert_eq!(first.key(key(KeyCode::Char(c), KeyModifiers::NONE)), None);
	}
	first
}

/// The screen waiting for the search of `query` to come back.
fn search_waiting(query: &str) -> FirstRun {
	let mut first = search_typing(query);
	assert_eq!(first.key(key(KeyCode::Enter, KeyModifiers::NONE)), None);
	first
}

/// The screen with two hits up: the mixture-of-experts one, then the plain one.
fn search_results() -> FirstRun {
	let mut first = search_waiting("qwen");
	first.results(vec![hit(true), hit(false)]);
	first
}

/// The screen with the first hit's quantisations up.
fn search_quants() -> FirstRun {
	let mut first = search_results();
	assert_eq!(first.key(key(KeyCode::Enter, KeyModifiers::NONE)), None);
	first
}

/// The screen with the first quantisation's confirmation up.
fn search_confirm() -> FirstRun {
	let mut first = search_quants();
	assert_eq!(first.key(key(KeyCode::Enter, KeyModifiers::NONE)), None);
	first
}

#[test]
fn the_machine_line_is_shown_and_clipped_at_40_columns() {
	let machine = machine_line();
	let wide = drawn(&screen().on(Some(machine.clone())).render_lines(80, 24));
	assert!(wide.iter().any(|l| l.contains(&machine)), "{wide:?}");

	// The compact screen has no room for the whole line: it is cut, and it still fits.
	let compact = drawn(&screen().on(Some(machine)).render_lines(40, 9));
	let row = compact
		.iter()
		.find(|l| l.contains("this machine:"))
		.expect("the machine line is on the compact screen");
	assert!(row.chars().count() <= 40, "{row:?}");
	assert!(row.ends_with('…'), "{row:?}");

	// Nothing was read, so nothing is said.
	assert!(
		drawn(&screen().render_lines(80, 24))
			.iter()
			.all(|l| !l.contains("this machine:"))
	);
}

#[test]
fn s_opens_the_search_and_the_offers_keys_do_nothing_there() {
	let mut first = screen();
	assert_eq!(first.key(key(KeyCode::Char('s'), KeyModifiers::NONE)), None);
	assert!(first.in_search());
	let text = shown(&first);
	assert!(
		text.iter().any(|l| l.contains("Search Hugging Face.")),
		"{text:?}"
	);
	assert!(
		text.iter()
			.any(|l| l.contains("Mixture-of-experts models come first"))
	);
	assert!(
		text.iter()
			.any(|l| l.contains("Only repositories from the publishers"))
	);

	// Space types into the box instead of ticking, and the arrows do not move the offers.
	first.key(key(KeyCode::Char(' '), KeyModifiers::NONE));
	first.key(key(KeyCode::Down, KeyModifiers::NONE));
	assert_eq!(first.ticked, vec![true, false, false, false, true, false]);
	assert_eq!(first.cursor, 0);
	// `a` types too, and does not open the key prompt.
	first.key(key(KeyCode::Backspace, KeyModifiers::NONE));
	first.key(key(KeyCode::Char('a'), KeyModifiers::NONE));
	let text = shown(&first);
	assert!(text.iter().any(|l| l.contains("› a▏")), "{text:?}");
	assert!(text.iter().all(|l| !l.contains("Paste an API key")));
}

#[test]
fn typing_backspace_and_paste_edit_the_query() {
	let mut first = search_typing("qwen");
	let text = shown(&first);
	assert!(text.iter().any(|l| l.contains("› qwen▏")), "{text:?}");
	first.key(key(KeyCode::Backspace, KeyModifiers::NONE));
	let text = shown(&first);
	assert!(text.iter().any(|l| l.contains("› qwe▏")), "{text:?}");
	// A paste is typed too, and its newlines are not.
	first.paste("3 30b\n");
	let text = shown(&first);
	assert!(text.iter().any(|l| l.contains("› qwe3 30b▏")), "{text:?}");
}

#[test]
fn enter_hands_the_query_over_once_and_with_nothing_typed_asks_for_the_popular_ones() {
	let mut first = search_typing("qwen 30b");
	assert_eq!(first.key(key(KeyCode::Enter, KeyModifiers::NONE)), None);
	assert_eq!(first.take_query(), Some("qwen 30b".to_string()));
	assert_eq!(first.take_query(), None);
	let text = shown(&first);
	assert!(
		text.iter()
			.any(|l| l.contains("Searching huggingface.co for “qwen 30b”…")),
		"{text:?}"
	);

	let mut empty = search_typing("");
	assert_eq!(empty.key(key(KeyCode::Enter, KeyModifiers::NONE)), None);
	assert_eq!(empty.take_query(), Some(String::new()));
	let text = shown(&empty);
	assert!(
		text.iter()
			.any(|l| l.contains("Asking huggingface.co for the popular models…")),
		"{text:?}"
	);
}

#[test]
fn the_results_show_the_mixture_of_experts_marked_and_the_cursor_on_the_first() {
	let first = search_results();
	let lines = first.render_lines(80, 24);
	let text = drawn(&lines);
	assert!(
		text.iter()
			.any(|l| l.contains("2 models from Hugging Face, mixture-of-experts first")),
		"{text:?}"
	);
	let moe_row = lines
		.iter()
		.find(|l| l.to_string().contains("Qwen3-30B-A3B-GGUF"))
		.expect("the mixture-of-experts hit is on the list");
	assert!(
		moe_row.to_string().contains("◆ Qwen3-30B-A3B-GGUF"),
		"{moe_row:?}"
	);
	let title = moe_row
		.spans
		.iter()
		.find(|span| span.content.contains("Qwen3-30B-A3B"))
		.expect("the title is its own span");
	assert_eq!(title.style.fg, Some(FLAME));
	// The row that is not under the cursor is the accent's nowhere.
	let plain_row = lines
		.iter()
		.find(|l| l.to_string().contains("Plain-7B-GGUF"))
		.expect("the plain hit is on the list");
	assert!(
		plain_row
			.spans
			.iter()
			.all(|span| span.style.fg != Some(FLAME))
	);
}

#[test]
fn moving_and_enter_reach_the_quantisations_with_the_cursor_on_the_first() {
	// Down to the second hit, and into its quantisations.
	let mut first = search_results();
	assert_eq!(first.key(key(KeyCode::Down, KeyModifiers::NONE)), None);
	assert_eq!(first.key(key(KeyCode::Enter, KeyModifiers::NONE)), None);
	let text = shown(&first);
	assert!(
		text.iter()
			.any(|l| l.contains("Plain-7B-GGUF, by quantisation:")),
		"{text:?}"
	);
	assert!(
		text.iter()
			.any(|l| l.contains("Q8_0 · 17.3 GB · comfortable"))
	);

	// The first hit's first quantisation holds the cursor.
	let mut first = search_quants();
	let lines = first.render_lines(80, 24);
	let row = lines
		.iter()
		.find(|l| l.to_string().contains("Q4_K_M · 17.3 GB"))
		.expect("the first quantisation is on the list");
	let note = row
		.spans
		.iter()
		.find(|span| span.content.contains("Q4_K_M"))
		.expect("the note is its own span");
	assert_eq!(note.style.fg, Some(FLAME));
	// Enter agrees to it, and the confirmation says so.
	assert_eq!(first.key(key(KeyCode::Enter, KeyModifiers::NONE)), None);
	assert!(
		shown(&first)
			.iter()
			.any(|l| l.contains("Install Qwen3-30B-A3B (Q4_K_M)?"))
	);
}

#[test]
fn enter_on_a_quantisation_confirms_it_with_its_lines() {
	let first = search_confirm();
	let text = shown(&first);
	assert!(
		text.iter()
			.any(|l| l.contains("Install Qwen3-30B-A3B (Q4_K_M)?")),
		"{text:?}"
	);
	assert!(
		text.iter()
			.any(|l| l.contains("by Qwen · Apache-2.0 · 1.2M downloads"))
	);
	assert!(text.iter().any(|l| l.contains("pinned to commit 3a1b2c")));
	assert!(text.iter().any(|l| {
		l.contains("It is pinned now, and checked against that pin once it is here.")
	}));
	assert!(text.iter().any(|l| l.contains("↵ install · esc back")));
}

#[test]
fn enter_on_the_confirmation_hands_the_repo_and_file_over_once_and_stays() {
	let mut first = search_confirm();
	assert_eq!(first.key(key(KeyCode::Enter, KeyModifiers::NONE)), None);
	assert_eq!(
		first.take_pick(),
		Some((
			"Qwen/Qwen3-30B-A3B-GGUF".to_string(),
			"Qwen3-30B-A3B-Q4_K_M.gguf".to_string()
		))
	);
	assert_eq!(first.take_pick(), None);
	assert!(first.in_search());
	assert!(
		shown(&first)
			.iter()
			.any(|l| l.contains("Install Qwen3-30B-A3B (Q4_K_M)?"))
	);
}

#[test]
fn picked_puts_the_new_model_on_the_offers_ticked_and_the_screen_back() {
	let mut first = search_confirm();
	first.picked(Offer {
		id: "Qwen/Qwen3-30B-A3B-GGUF:Qwen3-30B-A3B-Q4_K_M.gguf".to_string(),
		title: "Qwen3-30B-A3B".to_string(),
		bytes: 18_570_000_000,
		blurb: "30B in 3B active · from Hugging Face".to_string(),
		exclusive: false,
		ticked: false,
	});
	assert!(!first.in_search());
	// The chat model that answered before steps aside; the one that reads pictures stays.
	assert_eq!(
		first.ticked,
		vec![false, false, false, false, true, false, true]
	);
	assert_eq!(first.cursor, 6);
	assert!(shown(&first).iter().any(|l| l.contains("● Qwen3-30B-A3B")));
	// In offer order: the one that reads pictures, then the one that answers.
	assert_eq!(
		first.key(key(KeyCode::Enter, KeyModifiers::NONE)),
		Some(FirstRunAnswer::Fetch(vec![
			"lfm2.5-vl-450m".to_string(),
			"Qwen/Qwen3-30B-A3B-GGUF:Qwen3-30B-A3B-Q4_K_M.gguf".to_string(),
		]))
	);
}

#[test]
fn escape_steps_back_one_stage_at_a_time_and_the_last_one_leaves_the_search() {
	// Waiting steps back to the words.
	let mut first = search_waiting("qwen");
	assert_eq!(first.key(key(KeyCode::Esc, KeyModifiers::NONE)), None);
	let text = shown(&first);
	assert!(
		text.iter().any(|l| l.contains("Search Hugging Face.")),
		"{text:?}"
	);
	assert!(text.iter().any(|l| l.contains("› qwen▏")));

	// The confirmation steps back to the quantisations, those to the results, and those to
	// the words.
	let mut first = search_confirm();
	assert_eq!(first.key(key(KeyCode::Esc, KeyModifiers::NONE)), None);
	assert!(
		shown(&first)
			.iter()
			.any(|l| l.contains("Qwen3-30B-A3B-GGUF, by quantisation:"))
	);
	assert_eq!(first.key(key(KeyCode::Esc, KeyModifiers::NONE)), None);
	assert!(
		shown(&first)
			.iter()
			.any(|l| l.contains("2 models from Hugging Face"))
	);
	assert_eq!(first.key(key(KeyCode::Esc, KeyModifiers::NONE)), None);
	assert!(first.in_search());
	assert!(shown(&first).iter().any(|l| l.contains("› qwen▏")));

	// The words step back to the offers, which answer as they did.
	assert_eq!(first.key(key(KeyCode::Esc, KeyModifiers::NONE)), None);
	assert!(!first.in_search());
	assert_eq!(
		first.key(key(KeyCode::Enter, KeyModifiers::NONE)),
		Some(FirstRunAnswer::Fetch(vec![
			"lfm2.5-1.2b-instruct".to_string(),
			"lfm2.5-vl-450m".to_string(),
		]))
	);
}

#[test]
fn a_failed_search_is_said_and_the_words_stay() {
	let mut first = search_waiting("qwen");
	first.search_failed("huggingface.co did not answer".to_string());
	let text = shown(&first);
	assert!(
		text.iter()
			.any(|l| l.contains("× huggingface.co did not answer")),
		"{text:?}"
	);
	assert_eq!(first.key(key(KeyCode::Esc, KeyModifiers::NONE)), None);
	assert!(shown(&first).iter().any(|l| l.contains("› qwen▏")));
}

#[test]
fn an_empty_search_says_so_and_who_is_listed() {
	let mut first = search_waiting("qwen");
	first.nothing(
		"Only the publishers refinery lists are shown: Qwen, mlx-community.".to_string(),
	);
	let text = shown(&first);
	assert!(
		text.iter()
			.any(|l| l.contains("Nothing was offered for “qwen”.")),
		"{text:?}"
	);
	assert!(text.iter().any(|l| l.contains("mlx-community")));
	assert_eq!(first.key(key(KeyCode::Esc, KeyModifiers::NONE)), None);
	assert!(shown(&first).iter().any(|l| l.contains("› qwen▏")));
}

#[test]
fn a_model_that_could_not_be_recorded_is_said_and_the_confirmation_stays() {
	let mut first = search_confirm();
	first.fail("the model could not be recorded".to_string());
	let text = shown(&first);
	assert!(
		text.iter()
			.any(|l| l.contains("the model could not be recorded")),
		"{text:?}"
	);
	assert!(
		text.iter()
			.any(|l| l.contains("Install Qwen3-30B-A3B (Q4_K_M)?"))
	);
	// The pick is offered again on the same screen.
	assert_eq!(first.key(key(KeyCode::Enter, KeyModifiers::NONE)), None);
	assert_eq!(
		first.take_pick(),
		Some((
			"Qwen/Qwen3-30B-A3B-GGUF".to_string(),
			"Qwen3-30B-A3B-Q4_K_M.gguf".to_string()
		))
	);
	let lines = first.render_lines(80, 24);
	let row = lines
		.iter()
		.find(|l| l.to_string().contains("could not be recorded"))
		.expect("the failure is on the screen");
	assert!(row.spans.iter().any(|span| {
		span.style.fg == Some(crate::theme::ACCENT_ERR)
			&& span.content.contains("could not be recorded")
	}));
}

#[test]
fn every_search_row_fits_in_40_80_and_120_columns() {
	let long_query =
		"a query with very many words in it, all of which are searched for at once";
	let mut failed = search_waiting(long_query);
	failed.search_failed(
		"huggingface.co did not answer, and what it said back was long enough to \
		 want clipping all on its own"
			.to_string(),
	);
	let mut nothing = search_waiting("qwen");
	nothing.nothing(
		"Only the publishers refinery lists are shown, which today are Qwen, \
		 mlx-community, TheBloke and bartowski, and no others."
			.to_string(),
	);
	let mut rebuked = search_confirm();
	rebuked.fail(
		"the model could not be recorded, because the file it would have been \
		 written to was read-only"
			.to_string(),
	);
	let stages = [
		("typing", search_typing(long_query)),
		("waiting", search_waiting(long_query)),
		("failed", failed),
		("results", search_results()),
		("nothing", nothing),
		("quants", search_quants()),
		("confirm", search_confirm()),
		("confirm with an error", rebuked),
	];
	for width in [40u16, 80, 120] {
		for height in [9u16, 24] {
			for (stage, first) in &stages {
				for line in first.render_lines(width, height) {
					let text = line.to_string();
					assert!(
						line.width() <= usize::from(width),
						"{stage}: {text} does not fit {width} columns",
					);
				}
			}
		}
	}
}

#[test]
fn in_search_follows_the_screen() {
	let mut first = screen();
	assert!(!first.in_search());
	first.key(key(KeyCode::Char('s'), KeyModifiers::NONE));
	assert!(first.in_search());
	// The stages of the search are all the search.
	let quants = search_quants();
	assert!(quants.in_search());
	first.key(key(KeyCode::Esc, KeyModifiers::NONE));
	assert!(!first.in_search());
}
