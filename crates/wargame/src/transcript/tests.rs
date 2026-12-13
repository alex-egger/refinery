use super::*;

fn play(
	id: i64,
	side: &str,
	intent: &str,
	argument: &str,
	outcome: &str,
	ruling: &str,
) -> StoredMove {
	StoredMove {
		id,
		turn: 1,
		side_id: side.into(),
		intent: intent.into(),
		argument: argument.into(),
		action: "something filmed".into(),
		outcome: outcome.into(),
		ruling: ruling.into(),
	}
}

fn drawn(lines: &[Line<'static>]) -> Vec<String> {
	lines.iter().map(|line| line.to_string()).collect()
}

#[test]
fn a_table_draws_a_row_a_move_with_its_ruling_in_its_colour() {
	let moves = vec![
		play(
			1,
			"blue",
			"Hold the flight.",
			"The givens give four hours.",
			"ok",
			"stands on the givens",
		),
		play(
			2,
			"red",
			"Sweep the strait.",
			"The watchers start at first light.",
			"part",
			"half the watchers",
		),
		play(
			3,
			"red",
			"Strike the airfield.",
			"The guns reach it.",
			"fail",
			"no strikes ashore",
		),
		play(4, "blue", "Fuel at sea.", "The tanker is there.", "", ""),
	];
	let lines = drawn(&moves_lines(1, &moves, &[]));
	assert!(
		lines[0].starts_with("turn 1 · 4 moves · ruled by you"),
		"{}",
		lines[0]
	);
	let head = &lines[1];
	for word in ["#", "side", "intent", "argument", "ruling"] {
		assert!(head.contains(word), "{head}");
	}
	let first = &lines[2];
	assert!(
		!first.contains('|'),
		"the table is aligned text, not markdown: {first}"
	);
	assert!(first.contains("1") && first.contains("blue"), "{first}");
	assert!(first.contains("Hold the flight."), "{first}");
	assert!(first.contains("ok"), "{first}");
	assert!(first.contains("stands on the givens"), "{first}");
	let waiting = lines
		.iter()
		.find(|line| line.contains("Fuel at sea."))
		.unwrap_or_else(|| panic!("the unruled move is drawn: {lines:?}"));
	assert!(waiting.contains("wants a ruling"), "{waiting}");
	let failed = lines
		.iter()
		.find(|line| line.contains("Strike the airfield."))
		.unwrap_or_else(|| panic!("the failed move is drawn: {lines:?}"));
	assert!(failed.contains("fail"), "{failed}");
	assert!(failed.contains("no strikes ashore"), "{failed}");
}

#[test]
fn an_unruled_table_asks_and_names_its_moves() {
	let moves = vec![play(7, "blue", "Hold.", "The givens.", "", "")];
	let mut lines = drawn(&moves_lines(
		2,
		&moves,
		&["`red` did not move this turn: the run ended without a move".into()],
	));
	lines.push(ruling_ask(&[7]).to_string());
	let ask = lines.last().unwrap();
	assert!(ask.contains("you are the referee"), "{ask}");
	assert!(ask.contains("#7"), "{ask}");
	assert!(ask.contains("`<n> ok|part|fail - reason`"), "{ask}");
	assert!(
		lines[0].contains("1 move"),
		"one move is said so: {}",
		lines[0]
	);
	assert!(
		lines
			.iter()
			.any(|line| line.contains("did not move this turn")),
		"a silent side is named: {lines:?}"
	);
}

#[test]
fn the_hint_says_what_a_ruling_line_looks_like_and_what_is_left() {
	assert_eq!(
		ruling_hint(2),
		"awaiting your ruling (2 left): `<n> ok|part|fail - reason`, one a line"
	);
	assert!(ruling_hint(1).contains("(1 left)"), "{}", ruling_hint(1));
}

#[test]
fn a_game_opens_with_its_name_its_sides_and_its_turns() {
	let lines = drawn(&started_lines(
		"The Test Strait",
		&["Bluefleet".into(), "Redmar".into()],
		2,
	));
	assert_eq!(lines.len(), 1);
	assert!(
		lines[0]
			.contains("the game is on: \"The Test Strait\" — Bluefleet vs Redmar · 2 turns"),
		"{}",
		lines[0]
	);
}

#[test]
fn a_game_closes_with_why_what_where_and_what_to_watch() {
	// The path is shown as this platform writes it, and the line is read the same way.
	let log = std::path::Path::new("/work/wargames/strait-2026-12-06.md");
	let lines = drawn(&finished_lines(
		"played out",
		"",
		2,
		Spend {
			cost_usd: 0.4,
			tokens: 12_000,
			cached_tokens: 4_000,
		},
		Some(log),
		2,
	));
	assert!(
		lines[0].contains("the game is over: played out · 2 turns played · $0.4000 spent"),
		"{}",
		lines[0]
	);
	assert!(
		lines[0].contains("12000 tokens (4000 cached)"),
		"{}",
		lines[0]
	);
	assert!(
		lines[1].contains(&format!("the log is written to {}", log.display())),
		"{}",
		lines[1]
	);
	assert!(
		lines[2].contains("2 indicators became watches"),
		"{}",
		lines[2]
	);
	assert!(lines[2].contains("/watch"), "{}", lines[2]);
	let bare = drawn(&finished_lines(
		"played out",
		"",
		1,
		Spend::default(),
		None,
		0,
	));
	assert!(bare[0].contains("1 turn played"), "{}", bare[0]);
	assert!(bare[0].contains("0 tokens"), "{}", bare[0]);
	assert!(bare[1].contains("no log was written"), "{}", bare[1]);
	assert!(bare[2].contains("no indicator"), "{}", bare[2]);
}

#[test]
fn a_failed_after_action_is_said_under_the_close() {
	let lines = drawn(&finished_lines(
		"played out",
		"the after-action leaf did not run: no analysis was written",
		1,
		Spend {
			cost_usd: 0.1,
			..Spend::default()
		},
		None,
		0,
	));
	assert!(
		lines[1].contains("the after-action leaf did not run"),
		"{}",
		lines[1]
	);
}
