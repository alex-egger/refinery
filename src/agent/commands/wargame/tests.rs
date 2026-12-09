use super::*;

/// The started card names the game, its sides, its turns, its cap, the ruling ask, and what
/// it may cost — the whole of what a user agrees to when they start one.
#[test]
fn the_started_card_says_what_the_game_is_and_what_it_may_cost() {
	let scenario = scenario::parse(
		"title = \"The Test Strait\"\nturns = 2\nsituation = \"A strait.\"\n\
		 [sides.blue]\nname = \"Bluefleet\"\nobjective = \"Move it.\"\ncan = \"Ships.\"\n\
		 cannot = \"No strikes.\"\nprivate = \"Yours.\"\n\
		 [sides.red]\nname = \"Redmar\"\nobjective = \"Stop it.\"\ncan = \"Guns.\"\n\
		 cannot = \"No mines.\"\nprivate = \"Red's.\"\n",
	)
	.expect("a valid scenario");
	let lines: Vec<String> = started_note(&scenario, 0.5, None)
		.iter()
		.map(|line| line.to_string())
		.collect();
	assert_eq!(lines.len(), 3, "{lines:?}");
	assert!(
		lines[0].contains(
			"\"The Test Strait\" — Bluefleet vs Redmar · 2 turns · you are the referee"
		),
		"{}",
		lines[0]
	);
	assert!(
		lines[1].contains("asks you to rule")
			&& lines[1].contains("`<n> ok|part|fail - reason`")
			&& lines[1].contains("/game auto"),
		"{}",
		lines[1]
	);
	assert!(
		lines[2].contains("approval to spend") && lines[2].contains("$0.50"),
		"{}",
		lines[2]
	);
	// A game capped in tokens says so beside the dollars: the cap that stops a game on a
	// model that prices nothing.
	let capped: Vec<String> = started_note(&scenario, 0.5, Some(250_000))
		.iter()
		.map(|line| line.to_string())
		.collect();
	assert!(capped[2].contains("250000 tokens"), "{}", capped[2]);
}

#[test]
fn a_stem_reads_its_file_and_a_path_reads_itself() {
	let (scenario, slug) = read_scenario("berlin-1961").expect("a shipped stem");
	assert_eq!(slug, "berlin-1961");
	assert!(
		scenario.ground_truth.is_some(),
		"the referee holds a reading"
	);
	let error = read_scenario("../outside/the-workspace").expect_err("refused");
	assert!(
		error.contains("not a scenario this workspace holds"),
		"{error}"
	);
}

/// A turn count asked for after the scenario is read, and the scenario is what is left.
#[test]
fn a_trailing_turns_flag_is_read_and_the_scenario_is_left() {
	assert_eq!(split_turns("strait"), Ok(("strait", None)));
	assert_eq!(split_turns("strait --turns 3"), Ok(("strait", Some(3))));
	assert_eq!(split_turns("strait --turns=3"), Ok(("strait", Some(3))));
	assert_eq!(
		split_turns("scenarios/my game.toml --turns 12"),
		Ok(("scenarios/my game.toml", Some(12)))
	);
	assert_eq!(split_turns("--turns 3"), Ok(("", Some(3))));
	// A stem that merely ends in the word is a stem.
	assert_eq!(split_turns("berlin--turns"), Ok(("berlin--turns", None)));
	let refused = split_turns("strait --turns 0").expect_err("no turns is no game");
	assert!(refused.contains("1 to 30"), "{refused}");
	assert!(split_turns("strait --turns 31").is_err());
	assert!(split_turns("strait --turns many").is_err());
	assert!(split_turns("strait --turns").is_err());
}
