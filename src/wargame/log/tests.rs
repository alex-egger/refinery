use super::*;

fn game() -> GameRow {
	GameRow {
		id: 3,
		slug: "strait".into(),
		title: "The Strait of Vell".into(),
		situation: "A strait and a convoy.".into(),
		turns: 2,
		max_cost_usd: 1.0,
		started_at: "2026-12-05T10:00:00Z".into(),
		finished_at: "2026-12-05T10:40:00Z".into(),
		stop_reason: "played out".into(),
		cost_usd: 0.41,
		analysis: String::new(),
	}
}

fn side(id: &str, name: &str) -> StoredSide {
	StoredSide {
		side_id: id.into(),
		name: name.into(),
		objective: "Win the strait.".into(),
		can: "Its givens.".into(),
		cannot: "Nothing outside them.".into(),
		label: id.into(),
	}
}

fn play(
	id: i64,
	turn: i64,
	side: &str,
	intent: &str,
	outcome: &str,
	ruling: &str,
) -> StoredMove {
	StoredMove {
		id,
		turn,
		side_id: side.into(),
		intent: intent.into(),
		argument: "argued from the givens".into(),
		action: "something shown on a film".into(),
		outcome: outcome.into(),
		ruling: ruling.into(),
	}
}

#[test]
fn the_log_carries_the_title_the_sides_and_a_table_a_turn() {
	let text = render(
		&game(),
		&[side("nordmark", "Nordmark"), side("suthland", "Suthland")],
		&[
			play(
				1,
				1,
				"nordmark",
				"Find the convoy early.",
				"ok",
				"stands on the givens",
			),
			play(
				2,
				1,
				"suthland",
				"Launch the flight early.",
				"part",
				"half the flight",
			),
			play(
				3,
				2,
				"nordmark",
				"Approve from the battery.",
				"fail",
				"the givens hold the authority at the district",
			),
		],
	);
	assert!(text.starts_with("# The Strait of Vell"), "{text}");
	assert!(text.contains("**Nordmark** (`nordmark`)"), "{text}");
	assert!(text.contains("## Turn 1"), "{text}");
	assert!(text.contains("## Turn 2"), "{text}");
	assert!(
		text.contains("| 1 | nordmark | Find the convoy early. | ok — stands on the givens |"),
		"{text}"
	);
	assert!(
		text.contains("| 2 | suthland | Launch the flight early. | part — half the flight |"),
		"{text}"
	);
	assert!(
		text.contains("ruled fail — the givens hold the authority"),
		"{text}"
	);
	// A game's log carries no private note and no ground truth.
	assert!(!text.contains("private"), "{text}");
	assert!(text.contains("played out"), "{text}");
	assert!(text.contains("$0.4100"), "{text}");
}

#[test]
fn an_unruled_move_and_an_early_game_read_plainly() {
	let early = render(&game(), &[side("a", "A")], &[]);
	assert!(early.contains("No move has been made."), "{early}");
	let waiting = render(
		&game(),
		&[side("a", "A")],
		&[play(4, 1, "a", "Move.", "", "")],
	);
	assert!(waiting.contains("not yet ruled"), "{waiting}");
}

/// The file's name carries the game's own number, so a second game of one scenario on one
/// day does not write over the first.
#[test]
fn the_markdown_file_is_named_from_the_slug_the_day_and_the_game() {
	let path = markdown_path(Path::new("/work"), &game());
	assert_eq!(path, Path::new("/work/wargames/strait-2026-12-05-3.md"));
	let mut other = game();
	other.id = 4;
	assert_ne!(markdown_path(Path::new("/work"), &other), path);
}

#[test]
fn the_analysis_lands_at_the_end_when_it_is_there() {
	let mut with = game();
	with.analysis = "### Decision points\n- One.\n".into();
	let text = render(&with, &[], &[]);
	assert!(text.contains("## After action"), "{text}");
	assert!(text.ends_with("- One.\n"), "{text}");
}
