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
	let env = Env::from_toml_str(
		"personal = \"sk-test\"\nprovider = \"compatible\"\nor_url = \"https://gateway.example/v1\"\n\
		 model = \"kimi\"\n",
	)
	.expect("a hosted configuration");
	let lines: Vec<String> = started_note(&scenario, 0.5, None, &env)
		.iter()
		.map(|line| line.to_string())
		.collect();
	assert_eq!(lines.len(), 4, "{lines:?}");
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
	let capped: Vec<String> = started_note(&scenario, 0.5, Some(250_000), &env)
		.iter()
		.map(|line| line.to_string())
		.collect();
	assert!(capped[2].contains("250000 tokens"), "{}", capped[2]);
	// The card names what answers the leaves the scenario names no model for, and a game on the
	// model on this machine says what that keeps here.
	assert!(
		lines[3].contains(&format!("runs on `{}`", env.model)),
		"{}",
		lines[3]
	);
	let local = game_model::game_env(Some("local"), &env).expect("a local game");
	let air_gapped: Vec<String> = started_note(&scenario, 0.5, None, &local)
		.iter()
		.map(|line| line.to_string())
		.collect();
	assert!(
		air_gapped[3].contains("model on this machine") && air_gapped[3].contains("leaves it"),
		"{}",
		air_gapped[3]
	);
	// A side that names a model of its own is named on the card with it, before anything is spent.
	let two_models = scenario::parse(
		"title = \"The Two-Model Strait\"\nturns = 1\nsituation = \"A strait.\"\n\
		 [sides.blue]\nname = \"Bluefleet\"\nobjective = \"Move it.\"\ncan = \"Ships.\"\n\
		 cannot = \"No strikes.\"\nprivate = \"Yours.\"\nmodel = \"cheap\"\n\
		 [sides.red]\nname = \"Redmar\"\nobjective = \"Stop it.\"\ncan = \"Guns.\"\n\
		 cannot = \"No mines.\"\nprivate = \"Red's.\"\nmodel = \"glm\"\n",
	)
	.expect("a valid scenario");
	let named: Vec<String> = started_note(&two_models, 0.5, None, &env)
		.iter()
		.map(|line| line.to_string())
		.collect();
	assert_eq!(named.len(), 5, "{named:?}");
	assert!(
		named[4].contains("`blue` on `cheap`") && named[4].contains("`red` on `glm`"),
		"{}",
		named[4]
	);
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
		error
			.to_string()
			.contains("not a scenario this workspace holds"),
		"{error}"
	);
}

/// The flags asked for after the scenario are read, and the scenario is what is left.
#[test]
fn the_flags_after_a_scenario_are_read_and_the_scenario_is_left() {
	let asked = split_args("strait").expect("a stem");
	assert_eq!(asked.name, "strait");
	assert_eq!(asked.turns, None);
	assert_eq!(asked.model, None);

	let asked = split_args("strait --turns 3").expect("a turn count");
	assert_eq!((asked.name.as_str(), asked.turns), ("strait", Some(3)));
	let asked = split_args("strait --turns=3").expect("a turn count");
	assert_eq!((asked.name.as_str(), asked.turns), ("strait", Some(3)));

	// A path that holds spaces is left whole.
	let asked = split_args("scenarios/my game.toml --turns 12").expect("a path");
	assert_eq!(
		(asked.name.as_str(), asked.turns),
		("scenarios/my game.toml", Some(12))
	);

	// The model the game runs on, in either shape, and beside a turn count.
	let asked = split_args("strait --model local").expect("a model");
	assert_eq!(
		(asked.name.as_str(), asked.model.as_deref()),
		("strait", Some("local"))
	);
	let asked = split_args("strait --model=glm --turns 2").expect("a model and turns");
	assert_eq!(
		(asked.name.as_str(), asked.turns, asked.model.as_deref()),
		("strait", Some(2), Some("glm"))
	);

	// A flag with no scenario is no game.
	assert_eq!(split_args("--turns 3").expect("no scenario").name, "");
	// A stem that merely ends in a flag's word is a stem.
	assert_eq!(
		split_args("berlin--turns").expect("a stem").name,
		"berlin--turns"
	);

	let refused = split_args("strait --turns 0").expect_err("no turns is no game");
	assert!(refused.to_string().contains("1 to 30"), "{refused}");
	assert!(split_args("strait --turns 31").is_err());
	assert!(split_args("strait --turns many").is_err());
	assert!(split_args("strait --turns").is_err());
	assert!(split_args("strait --model").is_err());
}
