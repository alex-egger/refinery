//! The check a game makes before its first turn: every model it will run on must file a move.
//!
//! A model that never calls the harness's tool leaves "did not move this turn" at every table,
//! and a game played on one is a game of empty turns. The gate a model passes before it is used
//! at all lives in the tests beside this; this asks the same question at the moment a game
//! starts, so a model that was never gated — or one that has stopped calling tools since —
//! cannot take a game down with it.

use std::borrow::Cow;

use futures::future::join_all;
use rig::tool::RegisteredTool;

use crate::{
	briefing::{SidePrompt, side_instructions, side_prompt},
	game_model::{is_local, side_models},
	scenario::{Scenario, Side},
	tools::{MakeMove, MoveSlot},
};
use refinery_base::Error;
use refinery_base::ModelSpec;
use refinery_base::dotenv::Env;

use super::{
	Ledger,
	side::{EndTool, SideRun, SideRunner},
};

/// One side's leaf as the game's first turn would run it: the side's own instructions and the
/// turn-1 prompt, the real `make_move` tool and the real tool set. The method the scenario names
/// is left out: this asks whether a model calls a tool at all, not whether it argues a method.
fn probe_run(scenario: &Scenario, side: &Side, model: ModelSpec) -> (MoveSlot, SideRun) {
	let slot = MoveSlot::new();
	let tool = RegisteredTool::from_tool(MakeMove { slot: slot.clone() });
	let prompt = side_prompt(&SidePrompt {
		scenario,
		side,
		turn: 1,
		history: "",
		own_notes: "",
	});
	let run = SideRun::leaf(
		Cow::Borrowed("probe"),
		side_instructions(scenario, side, None),
		prompt,
		EndTool::Move { tool },
	)
	.with_model(Some(model));
	(slot, run)
}

/// The models a game will run on, each with the side whose leaf stands for it: every side's own
/// model, and the environment's model for the leaves that name none — the white cell and the
/// after-action. A model two sides share is asked once.
fn models_to_probe(scenario: &Scenario, env: &Env) -> Result<Vec<(ModelSpec, usize)>, Error> {
	// A leaf always has a model: its own, or the game's. A name this game cannot run — one
	// that does not parse, or one nothing here serves — refuses the probe, and the game with it.
	let models = side_models(scenario, &env.model, is_local(env))?;
	let mut probes: Vec<(ModelSpec, usize)> = Vec::new();
	for (index, side) in scenario.sides.iter().enumerate() {
		let model = &models[&side.id];
		if !probes.iter().any(|(known, _)| known == model) {
			probes.push((model.clone(), index));
		}
	}
	// The leaves that name no model run on the game's own; the first side's leaf asks.
	if !probes.iter().any(|(known, _)| *known == env.model) && !scenario.sides.is_empty() {
		probes.push((env.model.clone(), 0));
	}
	Ok(probes)
}

/// Probe every model a game will run on, and refuse the game unless each of them files a move.
///
/// The probes run side by side, one leaf a model, and what they spend is added to the game's
/// ledger: a game that starts after them counts what they cost. The sentence that refuses names
/// every model that filed nothing and what it wrote instead, so the fix is the model and not a
/// guess.
pub async fn probe_models<R: SideRunner>(
	scenario: &Scenario,
	env: &Env,
	runner: &R,
	ledger: &Ledger,
) -> Result<(), Error> {
	let probes: Vec<(ModelSpec, MoveSlot, SideRun)> = models_to_probe(scenario, env)?
		.into_iter()
		.map(|(model, index)| {
			let (slot, run) = probe_run(scenario, &scenario.sides[index], model.clone());
			(model, slot, run)
		})
		.collect();
	let outcomes = join_all(probes.iter().map(|(_, slot, run)| async move {
		let outcome = runner.run_side(run.clone()).await;
		(slot.take().is_some(), outcome)
	}))
	.await;
	let mut refused: Vec<String> = Vec::new();
	for ((model, _, _), (filed, outcome)) in probes.iter().zip(outcomes) {
		ledger.add(outcome.spend);
		if filed {
			continue;
		}
		let wrote = if outcome.note.is_empty() {
			String::new()
		} else {
			format!(" (it wrote: {})", outcome.note)
		};
		refused.push(format!("`{model}` filed no move{wrote}"));
	}
	if refused.is_empty() {
		return Ok(());
	}
	Err(format!(
		"the game cannot start: {} — a game on a model that does not call the harness's tool \
		 plays with empty turns. Prove the model with the gate (docs/LOCAL_SWARM.md) and start again",
		refused.join("; ")
	).into())
}
