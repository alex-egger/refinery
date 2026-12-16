use super::*;

const VALID: &str = r#"
		title = "The Test Strait"
		turns = 3
		situation = "Two fictional nations face each other across a strait."
		[sides.blue]
		name = "Bluefleet"
		objective = "Keep the convoy moving."
		can = "Five escorts."
		cannot = "No strikes ashore."
		private = "Your loop is slow at tracking."
		[sides.red]
		name = "Redmar"
		objective = "Stop the convoy."
		can = "Shore batteries."
		cannot = "No mines."
		private = "You know the convoy sails on the third."
	"#;

#[test]
fn a_valid_scenario_parses_whole() {
	let scenario = parse(VALID).expect("valid");
	assert_eq!(scenario.title, "The Test Strait");
	assert_eq!(scenario.turns, 3);
	assert_eq!(scenario.sides.len(), 2);
	assert_eq!(scenario.sides[0].id, "blue");
	assert_eq!(
		scenario.sides[0].private_brief,
		"Your loop is slow at tracking."
	);
	assert_eq!(scenario.sides[1].cannot, "No mines.");
	assert_eq!(scenario.ground_truth, None);
	assert_eq!(scenario.max_cost_usd, None);
	assert_eq!(scenario.max_tokens, None);
}

#[test]
fn every_optional_field_is_taken_when_there() {
	let with_referee = "title = \"The Test Strait\"\nturns = 3\nsituation = \"A strait and a convoy.\"\n\
			ground_truth = \"The referee knows the batteries are short.\"\nmax_cost_usd = 0.5\n\
			max_tokens = 250000\n\
			[sides.blue]\nname = \"Bluefleet\"\nobjective = \"Move it.\"\ncan = \"Ships.\"\n\
			cannot = \"No strikes.\"\nprivate = \"Yours.\"\n\
			[sides.red]\nname = \"Redmar\"\nobjective = \"Stop it.\"\ncan = \"Guns.\"\n\
			cannot = \"No mines.\"\nprivate = \"Red's.\"\n";
	let scenario = parse(with_referee).expect("valid");
	assert_eq!(
		scenario.ground_truth.as_deref(),
		Some("The referee knows the batteries are short.")
	);
	assert_eq!(scenario.max_cost_usd, Some(0.5));
	assert_eq!(scenario.max_tokens, Some(250_000));
}

#[test]
fn a_whole_number_cost_cap_is_taken() {
	let text = "title = \"t\"\nturns = 2\nsituation = \"s\"\nmax_cost_usd = 2\n\
			[sides.a]\nname = \"n\"\nobjective = \"o\"\ncan = \"c\"\ncannot = \"x\"\nprivate = \"p\"\n\
			[sides.b]\nname = \"n\"\nobjective = \"o\"\ncan = \"c\"\ncannot = \"x\"\nprivate = \"p\"\n";
	assert_eq!(parse(text).expect("valid").max_cost_usd, Some(2.0));
}

#[test]
fn each_broken_case_is_refused_with_where_it_is_wrong() {
	let one_side = "[sides.a]\nname = \"n\"\nobjective = \"o\"\ncan = \"c\"\ncannot = \"x\"\nprivate = \"p\"\n";
	let head = "title = \"t\"\nturns = 2\nsituation = \"s\"\n";
	let cases: [(&str, &str); 10] = [
		("not toml ==", "not TOML"),
		("", "no `title`"),
		(
			"title = \"t\"\nturns = 1\nsituation = \"s\"\n",
			"no `sides`",
		),
		(
			"title = \"t\"\nturns = 0\nsituation = \"s\"\n[sides.a]\nname = \"n\"\nobjective = \"o\"\ncan = \"c\"\ncannot = \"x\"\nprivate = \"p\"\n",
			"turns",
		),
		(
			"title = \"t\"\nturns = 99\nsituation = \"s\"\n[sides.a]\nname = \"n\"\nobjective = \"o\"\ncan = \"c\"\ncannot = \"x\"\nprivate = \"p\"\n",
			"1 to 30 turns",
		),
		(
			"title = \"t\"\nturns = 2\nsituation = \"s\"\nmax_cost_usd = 0\n[sides.a]\nname = \"n\"\nobjective = \"o\"\ncan = \"c\"\ncannot = \"x\"\nprivate = \"p\"\n",
			"more than zero",
		),
		(
			"title = \"t\"\nturns = 2\nsituation = \"s\"\nmax_tokens = 0\n[sides.a]\nname = \"n\"\n\
			 objective = \"o\"\ncan = \"c\"\ncannot = \"x\"\nprivate = \"p\"\n",
			"more than zero",
		),
		(
			&format!(
				"{head}[sides.a]\nname = \"n\"\nobjective = \"o\"\ncan = \"c\"\nprivate = \"p\"\n"
			),
			"sides.a has no `cannot`",
		),
		(&format!("{head}{one_side}"), "at least two"),
		(
			&format!(
				"{head}[sides.a]\nobjective = \"o\"\ncan = \"c\"\ncannot = \"x\"\nprivate = \"p\"\n"
			),
			"sides.a has no `name`",
		),
	];
	for (text, expected) in cases {
		let error = parse(text).expect_err("a broken case is refused");
		assert!(
			error.to_string().contains(expected),
			"`{error}` should name {expected}"
		);
	}
}

#[test]
fn five_sides_are_one_too_many() {
	let head = "title = \"t\"\nturns = 2\nsituation = \"s\"\n";
	let side = |id: &str| {
		format!(
			"[sides.{id}]\nname = \"n\"\nobjective = \"o\"\ncan = \"c\"\ncannot = \"x\"\nprivate = \"p\"\n"
		)
	};
	let text = format!(
		"{head}{}{}{}{}{}",
		side("a"),
		side("b"),
		side("c"),
		side("d"),
		side("e")
	);
	let error = parse(&text).expect_err("refused");
	assert!(error.to_string().contains("4 at most"), "{error}");
}

#[test]
fn a_side_model_or_skill_that_is_not_a_name_is_refused() {
	let head = "title = \"t\"\nturns = 2\nsituation = \"s\"\n";
	let text = format!(
		"{head}[sides.a]\nname = \"n\"\nobjective = \"o\"\ncan = \"c\"\ncannot = \"x\"\nprivate = \"p\"\nmodel = 5\n"
	);
	let error = parse(&text).expect_err("refused");
	assert!(
		error
			.to_string()
			.contains("sides.a.model is not a model's name"),
		"{error}"
	);
	let text = text.replace("model = 5", "skill = true");
	let error = parse(&text).expect_err("refused");
	assert!(
		error
			.to_string()
			.contains("sides.a.skill is not a method's name"),
		"{error}"
	);
}

#[test]
fn a_name_is_never_a_path() {
	let error = load(Path::new("/nowhere"), "../secrets/keys").expect_err("refused");
	assert!(
		error.to_string().contains("not a scenario's name"),
		"{error}"
	);
}
