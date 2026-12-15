/// The three shipped scenarios parse: they are the format's worked examples.
#[test]
fn the_shipped_scenarios_parse() {
	for name in ["strait", "berlin-1961", "grid", "high-water"] {
		let scenario =
			super::scenario::load(refinery_tools::workspace::WORKSPACE_ROOT.as_path(), name)
				.unwrap_or_else(|error| panic!("{name}: {error}"));
		assert!(!scenario.title.is_empty(), "{name}");
		assert!(scenario.sides.len() >= 2, "{name}");
		assert!(
			!scenario
				.situation
				.to_ascii_lowercase()
				.contains("ground_truth"),
			"{name}: the situation is not the referee's note"
		);
	}
}

/// The strait game is the sensor-to-effector loop in the scenario's own words: both sides
/// speak of find, fix, track, target, engage and assess, and no real name is in it.
#[test]
fn the_strait_scenario_is_built_around_the_loop() {
	let scenario = super::scenario::load(
		refinery_tools::workspace::WORKSPACE_ROOT.as_path(),
		"strait",
	)
	.expect("parsed");
	for word in ["find", "fix", "track", "target", "engage", "assess"] {
		assert!(
			scenario.situation.to_ascii_lowercase().contains(word),
			"the situation names {word}"
		);
	}
	for side in &scenario.sides {
		let said = format!(
			"{} {} {} {}",
			side.objective, side.can, side.cannot, side.private_brief
		)
		.to_ascii_lowercase();
		assert!(
			["find", "fix", "track", "target", "engage", "assess"]
				.iter()
				.any(|word| said.contains(word)),
			"{} speaks of its loop: {said}",
			side.id
		);
	}
	assert!(
		scenario.ground_truth.is_some(),
		"the referee holds a reading"
	);
}

/// Nothing in a shipped scenario reads as a real, current adversary: no real nation, base,
/// unit or operation is named, and the historical game says so.
#[test]
fn the_shipped_scenarios_name_nothing_real_to_plan_against() {
	let real = [
		"taiwan", "hormuz", "crimea", "ukraine", "russia", "china", "iran", "israel", "gaza",
		"yemen", "korea", "nato", "kuriles", "baltic",
	];
	for name in ["strait", "grid", "high-water"] {
		let scenario =
			super::scenario::load(refinery_tools::workspace::WORKSPACE_ROOT.as_path(), name)
				.expect("parsed");
		let said = format!(
			"{} {} {}",
			scenario.situation,
			scenario.title,
			scenario
				.sides
				.iter()
				.map(|side| {
					format!(
						"{} {} {} {}",
						side.name, side.objective, side.can, side.cannot
					)
				})
				.collect::<Vec<_>>()
				.join(" ")
		)
		.to_ascii_lowercase();
		for word in real {
			assert!(!said.contains(word), "{name} names {word}");
		}
	}
	// The historical game names its history, and says the record stops where it stops.
	let berlin = super::scenario::load(
		refinery_tools::workspace::WORKSPACE_ROOT.as_path(),
		"berlin-1961",
	)
	.expect("parsed");
	assert!(berlin.situation.contains("1961"), "the game is dated");
	assert!(
		berlin.situation.contains("record stops"),
		"{}",
		berlin.situation
	);
}

/// The high-water game puts two models at one table: it is the worked example of a scenario
/// that names a model for each side.
#[test]
fn the_high_water_scenario_names_a_model_for_each_side() {
	let scenario = super::scenario::load(
		refinery_tools::workspace::WORKSPACE_ROOT.as_path(),
		"high-water",
	)
	.expect("parsed");
	let named: Vec<&str> = scenario
		.sides
		.iter()
		.map(|side| side.model.as_deref().expect("every side names a model"))
		.collect();
	assert_eq!(named.len(), 2, "{named:?}");
	let specs: Vec<refinery_base::ModelSpec> = named
		.iter()
		.map(|name| name.parse().expect("a model this harness can run"))
		.collect();
	assert_ne!(
		specs[0], specs[1],
		"the sides do not share a model: {named:?}"
	);
	assert_eq!(scenario.turns, 2);
	assert_eq!(scenario.max_cost_usd, Some(0.25));
}
