//! The scenario file: `wargames/<name>.toml`, what a game is about, and who plays it.
//!
//! A scenario carries the situation, how many turns it runs, and up to four sides, each with its
//! own objective, what it may argue with, what it may not, and its own private brief. A
//! `ground_truth` may be written for the referee alone: the loop never puts it in a side's
//! context, and the log never stores it. Nothing in a shipped scenario reads as planning against
//! a real, current adversary: two are fictional and one is historical, and the four rules every
//! set of side instructions carries say a move is an argument in a game.

use std::path::Path;

use crate::loop_v1::tools::workspace::read_bounded_utf8;

/// The most turns a scenario may ask for. A game spends on every turn; one longer than this is a
/// campaign, not a game.
pub(crate) const MAX_TURNS: usize = 12;
/// The most sides a game may have.
pub(crate) const MAX_SIDES: usize = 4;
/// How much of a scenario file is read.
const MAX_FILE_BYTES: u64 = 256 * 1024;

/// A scenario read and checked: the game's title, its situation, and its sides in file order.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Scenario {
	pub(crate) title: String,
	pub(crate) turns: usize,
	pub(crate) situation: String,
	/// The referee's own reading, never a side's. `None` when the file carries none.
	pub(crate) ground_truth: Option<String>,
	/// The game's own cap, when the file names one. `None` runs on the configured one.
	pub(crate) max_cost_usd: Option<f64>,
	pub(crate) sides: Vec<Side>,
}

/// One side of a scenario, under its `[sides.<id>]` table.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Side {
	/// The table's key, as `blue`: how the log, the rulings and the sides name it.
	pub(crate) id: String,
	pub(crate) name: String,
	pub(crate) objective: String,
	/// What the side may argue with, as the scenario's givens.
	pub(crate) can: String,
	/// What the side may not argue with.
	pub(crate) cannot: String,
	/// The side's own brief. Shown to that side alone, never to another.
	pub(crate) private_brief: String,
	/// A model to run this side on, when the file names one.
	pub(crate) model: Option<String>,
	/// A method to argue with, as `matrix-game`, put into the side's instructions.
	pub(crate) skill: Option<String>,
}

/// Read `wargames/<name>.toml` under `root`. The name is one word, never a path.
pub(crate) fn load(root: &Path, name: &str) -> Result<Scenario, String> {
	if name.is_empty()
		|| !name
			.chars()
			.all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
	{
		return Err(format!(
			"`{name}` is not a scenario's name: it is the file's name without `.toml`, letters, digits, hyphens"
		));
	}
	let file = root.join("wargames").join(format!("{name}.toml"));
	let text = read_bounded_utf8(&file, MAX_FILE_BYTES).map_err(|error| {
		format!(
			"the scenario {} could not be read ({error})",
			file.display()
		)
	})?;
	parse(&text)
}

/// Parse the TOML text of a scenario, refusing a bad one with a sentence that says what is wrong
/// and where.
pub(crate) fn parse(text: &str) -> Result<Scenario, String> {
	let table: toml::Table = text
		.parse()
		.map_err(|error| format!("the scenario is not TOML that parses ({error})"))?;

	let title = text_field(&table, "title")?;
	let turns = turns_field(&table)?;
	let situation = text_field(&table, "situation")?;
	let ground_truth = optional_text(&table, "ground_truth")?;
	let max_cost_usd = cost_field(&table)?;

	let Some(sides) = table.get("sides") else {
		return Err(
			"the scenario has no `sides` table: a game needs at least two sides".into(),
		);
	};
	let toml::Value::Table(sides) = sides else {
		return Err("`sides` is not a table of `[sides.<id>]` tables".into());
	};
	if sides.is_empty() {
		return Err(
			"the scenario has no sides under `[sides.<id>]`: a game needs at least two".into(),
		);
	}
	if sides.len() > MAX_SIDES {
		return Err(format!(
			"the scenario names {} sides: a game plays with {} at most",
			sides.len(),
			MAX_SIDES
		));
	}
	let mut parsed: Vec<Side> = Vec::with_capacity(sides.len());
	for (id, value) in sides {
		let toml::Value::Table(side) = value else {
			return Err(format!("`sides.{id}` is not a table of the side's fields"));
		};
		let where_ = format!("sides.{id}");
		let name = side_text_field(side, &where_, "name")?;
		let objective = side_text_field(side, &where_, "objective")?;
		let can = side_text_field(side, &where_, "can")?;
		let cannot = side_text_field(side, &where_, "cannot")?;
		let private_brief = side_text_field(side, &where_, "private")?;
		let model = side
			.get("model")
			.map(|value| {
				value
					.as_str()
					.map(str::trim)
					.filter(|model| !model.is_empty())
					.map(str::to_string)
					.ok_or_else(|| format!("{where_}.model is not a model's name"))
			})
			.transpose()?;
		let skill = side
			.get("skill")
			.map(|value| {
				value
					.as_str()
					.map(str::trim)
					.filter(|skill| !skill.is_empty())
					.map(str::to_string)
					.ok_or_else(|| format!("{where_}.skill is not a method's name"))
			})
			.transpose()?;
		parsed.push(Side {
			id: id.clone(),
			name,
			objective,
			can,
			cannot,
			private_brief,
			model,
			skill,
		});
	}

	if parsed.len() < 2 {
		return Err(format!(
			"the scenario names {} side{}: a game plays with at least two, arguing against each other",
			parsed.len(),
			if parsed.len() == 1 { "" } else { "s" }
		));
	}

	Ok(Scenario {
		title,
		turns,
		situation,
		ground_truth,
		max_cost_usd,
		sides: parsed,
	})
}

/// A required top-level string that must not be empty once trimmed.
fn text_field(table: &toml::Table, field: &str) -> Result<String, String> {
	table
		.get(field)
		.and_then(toml::Value::as_str)
		.map(str::trim)
		.filter(|text| !text.is_empty())
		.map(str::to_string)
		.ok_or_else(|| {
			format!("the scenario has no `{field}` that is a piece of text: give it one")
		})
}

fn optional_text(table: &toml::Table, field: &str) -> Result<Option<String>, String> {
	match table.get(field) {
		None => Ok(None),
		Some(value) => value
			.as_str()
			.map(|text| Some(text.trim().to_string()))
			.ok_or_else(|| format!("the scenario's `{field}` is not a piece of text")),
	}
}

/// A turn count, 1 to [`MAX_TURNS`].
fn turns_field(table: &toml::Table) -> Result<usize, String> {
	let turns = table
		.get("turns")
		.and_then(toml::Value::as_integer)
		.ok_or_else(|| "the scenario has no `turns` that is a whole number".to_string())?;
	if turns < 1 || turns as usize > MAX_TURNS {
		return Err(format!(
			"the scenario's `turns` is {turns}: a game runs 1 to {MAX_TURNS} turns"
		));
	}
	Ok(turns as usize)
}

/// A cost cap in dollars, when the file names one. Zero and less is not a cap.
fn cost_field(table: &toml::Table) -> Result<Option<f64>, String> {
	match table.get("max_cost_usd") {
		None => Ok(None),
		Some(value) => {
			let cost = value
				.as_float()
				.or_else(|| value.as_integer().map(|whole| whole as f64))
				.ok_or_else(|| {
					"the scenario's `max_cost_usd` is not a number of dollars".to_string()
				})?;
			if !cost.is_finite() || cost <= 0.0 {
				return Err(format!(
					"the scenario's `max_cost_usd` is {cost}: a cap is more than zero"
				));
			}
			Ok(Some(cost))
		}
	}
}

/// A required field of one side, non-empty once trimmed.
fn side_text_field(side: &toml::Table, where_: &str, field: &str) -> Result<String, String> {
	side.get(field)
		.and_then(toml::Value::as_str)
		.map(str::trim)
		.filter(|text| !text.is_empty())
		.map(str::to_string)
		.ok_or_else(|| {
			format!("{where_} has no `{field}` that is a piece of text: give it one")
		})
}

#[cfg(test)]
mod tests {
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
	}

	#[test]
	fn every_optional_field_is_taken_when_there() {
		let with_referee = "title = \"The Test Strait\"\nturns = 3\nsituation = \"A strait and a convoy.\"\n\
			ground_truth = \"The referee knows the batteries are short.\"\nmax_cost_usd = 0.5\n\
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
		let cases: [(&str, &str); 9] = [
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
				"1 to 12 turns",
			),
			(
				"title = \"t\"\nturns = 2\nsituation = \"s\"\nmax_cost_usd = 0\n[sides.a]\nname = \"n\"\nobjective = \"o\"\ncan = \"c\"\ncannot = \"x\"\nprivate = \"p\"\n",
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
			assert!(error.contains(expected), "`{error}` should name {expected}");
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
		assert!(error.contains("4 at most"), "{error}");
	}

	#[test]
	fn a_side_model_or_skill_that_is_not_a_name_is_refused() {
		let head = "title = \"t\"\nturns = 2\nsituation = \"s\"\n";
		let text = format!(
			"{head}[sides.a]\nname = \"n\"\nobjective = \"o\"\ncan = \"c\"\ncannot = \"x\"\nprivate = \"p\"\nmodel = 5\n"
		);
		let error = parse(&text).expect_err("refused");
		assert!(
			error.contains("sides.a.model is not a model's name"),
			"{error}"
		);
		let text = text.replace("model = 5", "skill = true");
		let error = parse(&text).expect_err("refused");
		assert!(
			error.contains("sides.a.skill is not a method's name"),
			"{error}"
		);
	}

	#[test]
	fn a_name_is_never_a_path() {
		let error = load(Path::new("/nowhere"), "../secrets/keys").expect_err("refused");
		assert!(error.contains("not a scenario's name"), "{error}");
	}
}
