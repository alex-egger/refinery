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
		// A game played before the model was kept says nothing of one.
		model: String::new(),
		analysis: String::new(),
	}
}

fn side(id: &str, name: &str) -> StoredSide {
	side_on(id, name, "")
}

/// A side with the model that answered it, as the store keeps it.
fn side_on(id: &str, name: &str, model: &str) -> StoredSide {
	StoredSide {
		side_id: id.into(),
		name: name.into(),
		objective: "Win the strait.".into(),
		can: "Its givens.".into(),
		cannot: "Nothing outside them.".into(),
		label: id.into(),
		model: model.into(),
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

#[test]
fn the_json_log_carries_the_game_its_sides_and_every_move() {
	let value = json_value(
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
			play(2, 1, "suthland", "Launch the flight early.", "", ""),
		],
	);
	assert_eq!(value["format"], "refinery.wargame.log");
	assert_eq!(value["version"], 1);
	assert_eq!(value["game"]["id"], 3);
	assert_eq!(value["game"]["slug"], "strait");
	assert_eq!(value["game"]["status"], "finished");
	assert_eq!(value["game"]["stop_reason"], "played out");
	assert_eq!(value["game"]["cost_usd"], 0.41);
	assert_eq!(value["sides"][0]["id"], "nordmark");
	assert_eq!(value["sides"][1]["name"], "Suthland");
	assert_eq!(value["moves"][0]["side_id"], "nordmark");
	assert_eq!(value["moves"][0]["intent"], "Find the convoy early.");
	assert_eq!(value["moves"][0]["outcome"], "ok");
	assert_eq!(value["moves"][0]["ruling"], "stands on the givens");
	// A move that wants a ruling reads as one: its word and its reason are both empty.
	assert_eq!(value["moves"][1]["outcome"], "");
	assert_eq!(value["moves"][1]["ruling"], "");
	// A game's JSON log carries no private note and no ground truth, as its Markdown does not.
	assert!(value["moves"][0].get("private_note").is_none());
	assert!(value["game"].get("ground_truth").is_none());
}

#[test]
fn a_game_in_play_and_a_cost_that_is_not_a_number_read_plainly() {
	let mut open = game();
	open.finished_at = String::new();
	open.cost_usd = f64::NAN;
	let value = json_value(&open, &[], &[]);
	assert_eq!(value["game"]["status"], "in_play");
	assert!(value["game"]["cost_usd"].is_null());
	// One figure JSON cannot carry does not cost the export.
	assert!(serde_json::to_string(&value).is_ok());
}

#[test]
fn a_json_path_is_a_json_export_and_any_other_is_markdown() {
	assert!(is_json_path(Path::new("wargames/strait-2026-12-05-3.json")));
	assert!(is_json_path(Path::new("GAME.JSON")));
	assert!(!is_json_path(Path::new("wargames/strait-2026-12-05-3.md")));
	assert!(!is_json_path(Path::new("strait")));
}

/// The log says which model answered the game and each side that names one of its own, and a
/// game played before that was kept says nothing about it rather than guessing.
#[test]
fn the_log_names_the_model_of_the_game_and_of_each_side() {
	let mut with = game();
	with.model = "moonshotai/kimi-k3.1-pro".into();
	let sides = [
		side_on("nordmark", "Nordmark", "tencent/hy4-flash"),
		side_on("suthland", "Suthland", "z-ai/glm-5.3"),
	];
	let text = render(&with, &sides, &[]);
	assert!(
		text.contains("· model `moonshotai/kimi-k3.1-pro` ·"),
		"{text}"
	);
	assert!(text.contains("  runs on: `tencent/hy4-flash`\n"), "{text}");
	assert!(text.contains("  runs on: `z-ai/glm-5.3`\n"), "{text}");
	// A game played before the model was kept says nothing of one.
	let before = render(&game(), &[side("nordmark", "Nordmark")], &[]);
	assert!(!before.contains("model `"), "{before}");
	assert!(!before.contains("runs on"), "{before}");
	// The same in JSON: the names, and `null` where nothing was kept.
	let value = json_value(
		&with,
		&[
			side_on("nordmark", "Nordmark", "tencent/hy4-flash"),
			side("suthland", "Suthland"),
		],
		&[],
	);
	assert_eq!(value["game"]["model"], "moonshotai/kimi-k3.1-pro");
	assert_eq!(value["sides"][0]["model"], "tencent/hy4-flash");
	assert!(value["sides"][1]["model"].is_null());
	let old = json_value(&game(), &[side("nordmark", "Nordmark")], &[]);
	assert!(old["game"]["model"].is_null());
}
