//! The scenario file: `wargames/<name>.toml`, what a game is about, and who plays it.
//!
//! A scenario carries the situation, how many turns it runs, and up to four sides, each with its
//! own objective, what it may argue with, what it may not, and its own private brief. A
//! `ground_truth` may be written for the referee alone: the loop never puts it in a side's
//! context, and the log never stores it. Nothing in a shipped scenario reads as planning against
//! a real, current adversary: two are fictional and one is historical, and the four rules every
//! set of side instructions carries say a move is an argument in a game.

use std::path::Path;

use refinery_base::Error;
use refinery_base::error::Context as _;
use refinery_tools::workspace::read_bounded_utf8;

/// The most turns a scenario may ask for. A game spends on every turn and the table it argues
/// over grows with them: past this a side reads more table than game.
pub const MAX_TURNS: usize = 30;
/// The most sides a game may have.
pub(crate) const MAX_SIDES: usize = 4;
/// How much of a scenario file is read.
const MAX_FILE_BYTES: u64 = 256 * 1024;

/// A scenario read and checked: the game's title, its situation, and its sides in file order.
#[derive(Debug, Clone, PartialEq)]
pub struct Scenario {
	pub title: String,
	pub turns: usize,
	pub(crate) situation: String,
	/// The referee's own reading, never a side's. `None` when the file carries none.
	pub ground_truth: Option<String>,
	/// The game's own cap, when the file names one. `None` runs on the configured one.
	pub max_cost_usd: Option<f64>,
	/// The game's own token cap, when the file names one: what bounds a game played on a model
	/// that prices nothing. `None` runs on the configured one.
	pub max_tokens: Option<u64>,
	pub sides: Vec<Side>,
}

/// One side of a scenario, under its `[sides.<id>]` table.
#[derive(Debug, Clone, PartialEq)]
pub struct Side {
	/// The table's key, as `blue`: how the log, the rulings and the sides name it.
	pub id: String,
	pub name: String,
	pub(crate) objective: String,
	/// What the side may argue with, as the scenario's givens.
	pub(crate) can: String,
	/// What the side may not argue with.
	pub(crate) cannot: String,
	/// The side's own brief. Shown to that side alone, never to another.
	pub(crate) private_brief: String,
	/// A model to run this side on, when the file names one.
	pub model: Option<String>,
	/// A method to argue with, as `matrix-game`, put into the side's instructions.
	pub(crate) skill: Option<String>,
}

/// Read `wargames/<name>.toml` under `root`. The name is one word, never a path.
pub fn load(root: &Path, name: &str) -> Result<Scenario, Error> {
	if name.is_empty()
		|| !name
			.chars()
			.all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
	{
		return Err(format!(
			"`{name}` is not a scenario's name: it is the file's name without `.toml`, letters, digits, hyphens"
		).into());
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
pub fn parse(text: &str) -> Result<Scenario, Error> {
	let table: toml::Table = text
		.parse()
		.explained(|error| format!("the scenario is not TOML that parses ({error})"))?;

	let title = text_field(&table, "title")?;
	let turns = turns_field(&table)?;
	let situation = text_field(&table, "situation")?;
	let ground_truth = optional_text(&table, "ground_truth")?;
	let max_cost_usd = cost_field(&table)?;
	let max_tokens = tokens_field(&table)?;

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
		)
		.into());
	}
	let mut parsed: Vec<Side> = Vec::with_capacity(sides.len());
	for (id, value) in sides {
		let toml::Value::Table(side) = value else {
			return Err(format!("`sides.{id}` is not a table of the side's fields").into());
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
		)
		.into());
	}

	Ok(Scenario {
		title,
		turns,
		situation,
		ground_truth,
		max_cost_usd,
		max_tokens,
		sides: parsed,
	})
}

/// A required top-level string that must not be empty once trimmed.
fn text_field(table: &toml::Table, field: &str) -> Result<String, Error> {
	table
		.get(field)
		.and_then(toml::Value::as_str)
		.map(str::trim)
		.filter(|text| !text.is_empty())
		.map(str::to_string)
		.ok_or_else(|| {
			format!("the scenario has no `{field}` that is a piece of text: give it one")
		})
		.map_err(Error::from)
}

fn optional_text(table: &toml::Table, field: &str) -> Result<Option<String>, Error> {
	match table.get(field) {
		None => Ok(None),
		Some(value) => value
			.as_str()
			.map(|text| Some(text.trim().to_string()))
			.ok_or_else(|| format!("the scenario's `{field}` is not a piece of text"))
			.map_err(Error::from),
	}
}

/// A turn count, 1 to [`MAX_TURNS`].
fn turns_field(table: &toml::Table) -> Result<usize, Error> {
	let turns = table
		.get("turns")
		.and_then(toml::Value::as_integer)
		.ok_or_else(|| "the scenario has no `turns` that is a whole number".to_string())?;
	if turns < 1 || turns as usize > MAX_TURNS {
		return Err(format!(
			"the scenario's `turns` is {turns}: a game runs 1 to {MAX_TURNS} turns"
		)
		.into());
	}
	Ok(turns as usize)
}

/// A cost cap in dollars, when the file names one. Zero and less is not a cap.
fn cost_field(table: &toml::Table) -> Result<Option<f64>, Error> {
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
				)
				.into());
			}
			Ok(Some(cost))
		}
	}
}

/// A token cap, when the file names one. Zero and less is not a cap.
fn tokens_field(table: &toml::Table) -> Result<Option<u64>, Error> {
	match table.get("max_tokens") {
		None => Ok(None),
		Some(value) => {
			let tokens = value.as_integer().ok_or_else(|| {
				"the scenario's `max_tokens` is not a whole number of tokens".to_string()
			})?;
			if tokens <= 0 {
				return Err(format!(
					"the scenario's `max_tokens` is {tokens}: a cap is more than zero"
				)
				.into());
			}
			Ok(Some(tokens as u64))
		}
	}
}

/// A required field of one side, non-empty once trimmed.
fn side_text_field(side: &toml::Table, where_: &str, field: &str) -> Result<String, Error> {
	side.get(field)
		.and_then(toml::Value::as_str)
		.map(str::trim)
		.filter(|text| !text.is_empty())
		.map(str::to_string)
		.ok_or_else(|| {
			format!("{where_} has no `{field}` that is a piece of text: give it one")
		})
		.map_err(Error::from)
}

#[cfg(test)]
mod tests;
