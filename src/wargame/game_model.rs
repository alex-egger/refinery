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

use crate::{
	dotenv::{CompletionRoute, Env, Provider},
	local,
	model::ModelSpec,
	wargame::{engine::side::leaf_model, scenario::Scenario},
};

/// Whether a game under this configuration is answered by the server on this machine.
pub(crate) fn is_local(env: &Env) -> bool {
	env.provider == Provider::Local
}

/// The configuration a game runs under, for the model the user chose for it.
///
/// Without a choice the game runs as the session does: the session's provider, and the model
/// the session was configured with. `local` answers every leaf from the server on this machine.
/// Any other name is that model on the session's provider, and is refused when the session
/// itself answers through the model on this machine: nothing there could serve it.
pub(crate) fn game_env(choice: Option<&str>, env: &Env) -> Result<Env, String> {
	let Some(raw) = choice.map(str::trim).filter(|name| !name.is_empty()) else {
		return Ok(env.clone());
	};
	let spec: ModelSpec = raw
		.parse()
		.map_err(|error| format!("`{raw}` is not a model this harness can run: {error}"))?;
	if spec == ModelSpec::Local {
		return Ok(local_env(env));
	}
	if is_local(env) {
		return Err(format!(
			"this session answers through the model on this machine, so a game on it cannot \
			 reach `{spec}`: name `local`, or start a session that has a provider key"
		));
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

/// Refuse a scenario whose sides name models this game cannot reach.
///
/// A side's own model wins over the game's, so a hosted name inside a local game is refused
/// here, before a turn is played, rather than answered by a server that would never serve it.
/// A name that does not parse is refused too: a side that names a model and silently runs on
/// another is a side whose scenario lies.
pub(crate) fn check_scenario(scenario: &Scenario, env: &Env) -> Result<(), String> {
	for side in &scenario.sides {
		let Some(named) = side.model.as_deref() else {
			continue;
		};
		let spec: ModelSpec = named.parse().map_err(|error| {
			format!(
				"side `{}` names a model that cannot be run: {error}",
				side.id
			)
		})?;
		// The refusal names what the scenario said and what that resolves to, so the fix is
		// the line to edit.
		leaf_model(Some(spec), env)
			.map_err(|why| format!("side `{}` names `{named}`: {why}", side.id))?;
	}
	Ok(())
}

#[cfg(test)]
mod tests;
