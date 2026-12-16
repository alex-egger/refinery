//! `refinery doctor`: what this machine is set up to answer with, and what is missing.
//!
//! It reads the same places a session reads and prints what it found, in the order a session
//! reads them. It calls no provider, so a key that is here and wrong looks exactly like one
//! that works, and the report says so rather than pretending otherwise. With `--fetch` it brings
//! what the report says is missing for a session on this machine: the engine, and the chat model
//! that answers, and with `--all` every other model there is.

use std::{io::Write, process::ExitCode};

use crate::cli::DoctorArgs;
use refinery_base::Error;
use refinery_base::dotenv::{Env, KeyPlace, Provider};
use refinery_models::machine::{self, machine_line};
use refinery_models::models::{self, Model};

/// Which of the places a key is read from is the user's own configuration file. The probe's
/// order is fixed, and this is the fourth of the five.
pub(crate) const USER_CONFIG_PLACE: usize = 3;

/// One model, as the report reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ModelFact {
	pub id: &'static str,
	pub title: &'static str,
	pub bytes: u64,
	pub here: bool,
	pub outstanding: u64,
}

/// The engine that serves the model on this machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct EngineFact {
	pub path: Option<String>,
	pub here: bool,
	/// Whether mistral.rs publishes a build for this platform.
	pub buildable: bool,
}

/// Everything the report is written from. It is gathered from the machine once, and the report
/// is written from it, so the tests never touch a machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Facts {
	pub provider: Provider,
	pub source: String,
	/// Whether the key and the address came from the workspace's own file, which a session
	/// cannot tell from any other file until it is said.
	pub source_is_project: bool,
	pub model: String,
	/// Where the model's requests are sent, as the session says it.
	pub endpoint: String,
	/// Why the configuration did not read, when it did not.
	pub config_error: Option<String>,
	pub places: Vec<KeyPlace>,
	pub chosen: Option<usize>,
	pub forced_local: Option<String>,
	pub config: Option<String>,
	pub config_here: bool,
	/// What the machine has, as one line: how much memory, how much room left, and the largest
	/// model comfortable in it. The fits elsewhere in the report are estimates read from this.
	pub machine: String,
	/// The chat model that answers on this machine.
	pub chat: ModelFact,
	pub models: Vec<ModelFact>,
	pub engine: EngineFact,
}

/// Read the machine: the configuration, the places a key is looked for, the models and the
/// engine.
pub(crate) fn gather() -> Facts {
	let probe = refinery_base::dotenv::probe();
	let (provider, source, source_is_project, model, endpoint, config_error) = match Env::new()
	{
		Ok(env) => (
			env.provider,
			env.source.clone(),
			env.source_is_project,
			env.model.to_string(),
			env.endpoint_line(),
			None,
		),
		Err(error) => (
			Provider::Local,
			"the configuration did not read".to_string(),
			false,
			"—".to_string(),
			"—".to_string(),
			Some(error.to_string()),
		),
	};
	let config = refinery_base::dotenv::user_config_dir().map(|dir| dir.join("config.toml"));
	let engine = refinery_models::local::engine_path();
	Facts {
		provider,
		source,
		source_is_project,
		model,
		endpoint,
		config_error,
		places: probe.places,
		chosen: probe.chosen,
		forced_local: probe.forced_local,
		config_here: config.as_ref().is_some_and(|path| path.is_file()),
		config: config.map(|path| path.display().to_string()),
		machine: machine_line(machine::machine()),
		chat: model_fact(models::answering()),
		models: models::all().iter().map(model_fact).collect(),
		engine: EngineFact {
			here: engine.as_ref().is_some_and(|path| path.is_file()),
			path: engine.map(|path| path.display().to_string()),
			buildable: refinery_models::local::engine_buildable(),
		},
	}
}

/// One model's facts, read from the cache.
fn model_fact(model: &'static Model) -> ModelFact {
	let dir = models::dir(model);
	ModelFact {
		id: model.id,
		title: model.title,
		bytes: model.bytes(),
		here: models::installed(model),
		outstanding: dir
			.as_deref()
			.map_or(model.bytes(), |dir| models::outstanding_in(dir, model)),
	}
}

/// The report, one line each, in the order they are read out.
pub(crate) fn report(facts: &Facts) -> Vec<String> {
	let mut lines = vec!["refinery doctor".to_string(), String::new()];
	// The machine is said first, for the fits of the models below are estimates read from it.
	lines.push(field("machine", &facts.machine));
	lines.push(field(
		"answering",
		&format!("{} · {}", facts.provider, facts.source),
	));
	lines.push(field("model", &facts.model));
	// Where the model's requests are sent, and which file chose that, so a project's own
	// `.env.toml` cannot point a session anywhere without the report saying so.
	lines.push(field("endpoint", &facts.endpoint));
	lines.push(field("config file", &config_line(facts)));
	lines.push(String::new());
	lines.push("where a key is looked for — the first place that holds one wins:".to_string());
	for (index, place) in facts.places.iter().enumerate() {
		let mark = if Some(index) == facts.chosen {
			"→"
		} else if place.holds {
			"✓"
		} else {
			"·"
		};
		lines.push(format!("  {mark} {} — {}", place.name, place.detail));
	}
	match (&facts.forced_local, facts.chosen) {
		(Some(why), _) => {
			lines.push(format!("  → the model on this machine, asked for by {why}"))
		}
		(None, None) => {
			lines.push("  → none of them: the model on this machine".to_string());
		}
		_ => {}
	}
	lines.push(String::new());
	lines.push("models on this machine:".to_string());
	for model in &facts.models {
		lines.push(format!(
			"  {} {:<22} {:>8}   {}{}",
			if model.here { "●" } else { "○" },
			model.title,
			models::size(model.bytes),
			stands(model),
			if model.id == facts.chat.id {
				" · answers"
			} else {
				""
			}
		));
	}
	lines.push(field("engine", &engine_line(facts)));
	lines.push(String::new());
	for warning in warnings(facts) {
		lines.push(format!("  ! {warning}"));
	}
	lines.push(field("next", &next(facts)));
	lines.push(String::new());
	lines.push(
		"No provider was called: a key that is here and wrong looks the same as one that works."
		.to_string(),
	);
	lines
}

/// One line of the report's own fields.
fn field(label: &str, value: &str) -> String {
	format!("  {label:<14}{value}")
}

/// Where a model stands, in words.
fn stands(model: &ModelFact) -> String {
	if model.here {
		"here".to_string()
	} else if model.outstanding < model.bytes {
		format!(
			"{} of it came down",
			models::size(model.bytes - model.outstanding)
		)
	} else {
		"not here".to_string()
	}
}

fn config_line(facts: &Facts) -> String {
	match (&facts.config, facts.config_here) {
		(Some(path), true) => path.clone(),
		(Some(path), false) => format!("{path} · not there yet"),
		(None, _) => "no configuration directory on this machine".to_string(),
	}
}

fn engine_line(facts: &Facts) -> String {
	let Some(path) = &facts.engine.path else {
		return "no cache directory on this machine".to_string();
	};
	if facts.engine.here {
		format!("{path} · here")
	} else if facts.engine.buildable {
		format!("{path} · not here; fetched on the first start, 36 MB")
	} else {
		format!("{path} · not here, and mistral.rs has no build for this platform")
	}
}

/// What is worth saying that the lines above do not already say.
pub(crate) fn warnings(facts: &Facts) -> Vec<String> {
	let mut out = Vec::new();
	if let Some(error) = &facts.config_error {
		out.push(format!("the configuration did not read: {error}"));
	}
	if facts.source_is_project {
		out.push(format!(
			"the key and the address come from {}: a project's own file decides where this session's requests are sent",
			facts.source
		));
	}
	if let Some(chosen) = facts.chosen {
		for place in facts
			.places
			.iter()
			.skip(chosen + 1)
			// One variable can answer in two places, when what is exported stands over a
			// file's: it is one key, and does not lose to itself.
			.filter(|place| place.holds && place.detail != facts.places[chosen].detail)
		{
			out.push(format!(
				"the key in {} is not used: {} comes first",
				place.detail, facts.places[chosen].name
			));
		}
	}
	if let Some(why) = &facts.forced_local
		&& facts.places.iter().any(|place| place.holds)
	{
		out.push(format!(
			"a key was found, and {why} asks for the model on this machine anyway"
		));
	}
	if facts.provider == Provider::Local && !facts.chat.here {
		out.push(format!(
			"the model that answers with no key ({}) is not on this machine: `refinery doctor --fetch` fetches it, {}",
			facts.chat.title,
			models::size(facts.chat.bytes)
		));
	}
	if facts.provider == Provider::Local && !facts.engine.here && !facts.engine.buildable {
		out.push(
			"mistral.rs has no build for this platform, so nothing here can serve a model: a key is the only way to answer"
				.to_string(),
		);
	}
	out
}

/// What to do next, in one line.
fn next(facts: &Facts) -> String {
	if ready(facts) {
		"nothing to do: a session can answer as this is".to_string()
	} else {
		"nothing can answer yet: run `refinery setup` to paste an API key, or `refinery doctor --fetch` to bring the model that answers"
			.to_string()
	}
}

/// Whether a session started here would have something to answer with.
pub(crate) fn ready(facts: &Facts) -> bool {
	facts.config_error.is_none()
		&& (facts.provider != Provider::Local
			|| (facts.chat.here && (facts.engine.here || facts.engine.buildable)))
}

/// The one line `refinery setup` opens with.
pub(crate) fn headline(facts: &Facts) -> String {
	format!(
		"answering {} · {} · model {}",
		facts.provider, facts.source, facts.model
	)
}

/// The report as one piece of text, a line each with its newline.
fn render(facts: &Facts) -> String {
	let mut out = String::new();
	for line in report(facts) {
		out.push_str(&line);
		out.push('\n');
	}
	out
}

/// Print the report, and exit with what it found: success when a session could answer. With
/// `--fetch`, what a session needs to answer here is fetched after the report, and what to do
/// next is said again from the machine as it is then.
pub fn run_doctor(args: &DoctorArgs) -> ExitCode {
	let facts = gather();
	if !print_report(&facts) {
		return ExitCode::FAILURE;
	}
	let after = if args.fetch {
		match fetch(args.all) {
			Ok(()) => gather(),
			Err(error) => {
				eprintln!("refinery doctor: {error}");
				return ExitCode::FAILURE;
			}
		}
	} else {
		facts
	};
	if args.fetch {
		let mut out = std::io::stdout().lock();
		let _ = writeln!(out, "{}", field("next", &next(&after)));
	}
	if ready(&after) {
		ExitCode::SUCCESS
	} else {
		ExitCode::FAILURE
	}
}

/// The report in one write. `false` when it could not be written and the reader is still there;
/// a reader that has gone away (`refinery doctor | head`) is not a failure, and the exit code
/// still says whether a session could answer here.
fn print_report(facts: &Facts) -> bool {
	let mut out = std::io::stdout().lock();
	let written = out
		.write_all(render(facts).as_bytes())
		.and_then(|()| out.flush());
	match written {
		Ok(()) => true,
		Err(error) if error.kind() == std::io::ErrorKind::BrokenPipe => true,
		Err(error) => {
			eprintln!("refinery doctor: {error}");
			false
		}
	}
}

/// What `--fetch` brings: the engine that serves the models, the chat model that answers, and
/// with `--all` every model there is.
fn fetch(all: bool) -> Result<(), Error> {
	crate::setup::fetch_with_engine(&crate::setup::wanted_for(all))
}

#[cfg(test)]
mod tests;
