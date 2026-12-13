//! The model a whole game runs on, and where it is reached.
//!
//! A game is played by leaves: one a side, the white cell, the after-action. Which model answers
//! them is a choice made once for the game. A scenario may still name a model for a side, and
//! that name wins, but the game decides what a leaf that names none runs on, and whether
//! anything a leaf writes may leave this machine at all.
//!
//! `local` is the air-gapped choice, and it is not a model id sent to the configured provider:
//! that would carry the scenario, and a side's private brief with it, to a hosted API. It
//! switches the provider. Every leaf is answered by the server on this machine, the tools that
//! fetch from the network are not mounted, and a side that names a hosted model is refused
//! rather than answered by a server that would never serve it.
//!
//! The refusal has a mirror: a game that is not answered by this machine's server refuses a
//! side that names `local`, because nothing it answers through serves that model.

use std::collections::BTreeMap;

use crate::scenario::Scenario;
use refinery_base::Error;
use refinery_base::ModelSpec;
use refinery_base::dotenv::{CompletionRoute, Env, Provider};
use refinery_base::error::Context as _;
use refinery_models::local;

/// Whether a game under this configuration is answered by the server on this machine.
pub fn is_local(env: &Env) -> bool {
	env.provider == Provider::Local
}

/// The configuration a game runs under, for the model the user chose for it.
///
/// Without a choice the game runs as the session does: the session's provider, and the model
/// the session was configured with. `local` answers every leaf from the server on this machine.
/// Any other name is that model on the session's provider, and is refused when the session
/// itself answers through the model on this machine: nothing there could serve it.
pub fn game_env(choice: Option<&str>, env: &Env) -> Result<Env, Error> {
	let Some(raw) = choice.map(str::trim).filter(|name| !name.is_empty()) else {
		return Ok(env.clone());
	};
	let spec: ModelSpec = raw
		.parse()
		.context("`{raw}` is not a model this harness can run")?;
	if spec == ModelSpec::Local {
		return Ok(local_env(env));
	}
	if is_local(env) {
		return Err(format!(
			"this session answers through the model on this machine, so a game on it cannot \
			 reach `{spec}`: name `local`, or start a session that has a provider key"
		)
		.into());
	}
	Ok(Env {
		model: spec,
		..env.clone()
	})
}

/// The configuration for a game played on the server on this machine: no key, the loopback
/// address, chat completions, and the one model that server serves.
fn local_env(env: &Env) -> Env {
	Env {
		api_key: String::new(),
		base_url: local::base_url(),
		provider: Provider::Local,
		route: Some(CompletionRoute::Chat),
		model: ModelSpec::Local,
		source: "the model on this machine, asked for by this game".to_string(),
		..env.clone()
	}
}

/// The model one leaf of a game runs on: the one the scenario named for it, or else the game's
/// own. A name that does not parse is refused rather than dropped: a side that names a model
/// and silently runs on another is a side whose scenario lies.
pub(crate) fn leaf_spec(
	named: Option<&str>,
	game: &ModelSpec,
	on_this_machine: bool,
) -> Result<ModelSpec, Error> {
	let Some(raw) = named.map(str::trim).filter(|name| !name.is_empty()) else {
		return Ok(game.clone());
	};
	let spec: ModelSpec = raw
		.parse()
		.context("`{raw}` is not a model this harness can run")?;
	leaf_on(spec, on_this_machine)
}

/// A leaf that named a model, checked against where the game is answered.
///
/// A game answered by the model on this machine refuses a hosted name: that server answers with
/// the one model it serves whatever a leaf asks for, so a side that believed it argued on a
/// hosted model would be arguing on this machine's. A game answered anywhere else refuses
/// `local` for the mirror reason: nothing it answers through serves the model on this machine,
/// and a side recorded as having run on it would never have reached it.
pub(crate) fn leaf_on(named: ModelSpec, on_this_machine: bool) -> Result<ModelSpec, Error> {
	if on_this_machine && named != ModelSpec::Local {
		return Err(format!(
			"this game runs on the model on this machine and a leaf named `{named}`: a game \
			 that must not leave this machine cannot reach a hosted model"
		)
		.into());
	}
	if !on_this_machine && named == ModelSpec::Local {
		return Err(format!(
			"this game is not answered by the model on this machine, so a leaf cannot name \
			 `{named}`: nothing it answers through serves it. Start the whole game with \
			 `--model local`, or name a model this game can reach"
		)
		.into());
	}
	Ok(named)
}

/// Every side's model, by side id: what each side's leaf runs on, resolved once for the game.
/// The refusal names the side and what the scenario said, so the fix is the line to edit.
pub(crate) fn side_models(
	scenario: &Scenario,
	game: &ModelSpec,
	on_this_machine: bool,
) -> Result<BTreeMap<String, ModelSpec>, Error> {
	let mut models = BTreeMap::new();
	for side in &scenario.sides {
		let model = leaf_spec(side.model.as_deref(), game, on_this_machine).map_err(
			|why| match side.model.as_deref() {
				Some(named) => format!("side `{}` names `{named}`: {why}", side.id),
				None => format!("side `{}`: {why}", side.id),
			},
		)?;
		models.insert(side.id.clone(), model);
	}
	Ok(models)
}

/// Refuse a scenario whose sides name models this game cannot reach.
///
/// A side's own model wins over the game's, so a name this game cannot run is refused here,
/// before a turn is played, rather than answered by a server that would never serve it.
pub fn check_scenario(scenario: &Scenario, env: &Env) -> Result<(), Error> {
	side_models(scenario, &env.model, is_local(env)).map(|_| ())
}

#[cfg(test)]
mod tests;
