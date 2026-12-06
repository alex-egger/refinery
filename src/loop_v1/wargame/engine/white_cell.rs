//! The white cell: the referee's leaf. One briefed run over one table that rules every move
//! waiting for a ruling through its `rule` tool, one call a move.
//!
//! It is handed the scenario — the situation, each side's may and may not, and the ground truth
//! when the file carries one, which no side and no log ever sees — the table with the unruled
//! moves marked, and the rulings already given at that table. It runs under the label
//! `white-cell`, so `/usage` names it. It rules; it does not play: it never says what a side
//! should have done, and it scores no side.

use std::borrow::Cow;

use rig::tool::RegisteredTool;

use crate::loop_v1::wargame::{
	briefing::{SIDE_TOOLS, moves_table},
	scenario::Scenario,
	tools::{Rule, RulingSlot},
};
use crate::loop_v1::{budget::SubagentRunLimits, memory::StoredMove, skills};

use super::side::{EndTool, SideRun, SideRunner};
use super::{SIDE_MAX_TOKENS, SIDE_MAX_TURNS};

/// The method the white cell runs under: how a referee rules, the same text `/skills` shows.
const METHOD: &str = "white-cell";

/// Run the white cell over one table. `pending` are the numbers of the moves that still want a
/// ruling; the rulings land in `slot`, and the caller reads them there. An `Err` says the run
/// ended with moves still unruled, and the caller may try once more.
pub(crate) async fn run_white_cell<R: SideRunner>(
	scenario: &Scenario,
	moves: &[StoredMove],
	pending: &[i64],
	slot: RulingSlot,
	runner: &R,
	max_cost_usd: Option<f64>,
) -> Result<(), String> {
	let method = skills::builtin(METHOD).unwrap_or_default();
	let mut who = String::new();
	for side in &scenario.sides {
		who.push_str(&format!(
			"- {} (`{}`): {}\n  may argue with: {}\n  may not: {}\n",
			side.name, side.id, side.objective, side.can, side.cannot,
		));
	}
	let mut truth = String::new();
	if let Some(ground_truth) = &scenario.ground_truth {
		truth.push_str(&format!(
			"\nThe ground truth, yours alone and no side's. Rule against it where a move \
			 depends on it:\n\n{ground_truth}\n"
		));
	}
	let instructions = format!(
		"You are the white cell, the referee of the played matrix game `{}`. You rule the \
		 moves; you do not play: you never say what a side should have done, and you score no \
		 side. You end your run by calling `rule` once a move, until every move that wants a \
		 ruling has one.\n\n{method}",
		scenario.title,
	);
	let prompt = format!(
		"The game `{}` stands at its table. The moves that want a ruling are: {}.\n\n\
		 The situation:\n\n{}\n\nThe sides:\n\n{who}{truth}\n\
		 The moves so far, the unruled marked:\n\n{table}\n\
		 Rule every move that wants one, one `rule` call each.",
		scenario.title,
		pending
			.iter()
			.map(|id| format!("#{id}"))
			.collect::<Vec<_>>()
			.join(", "),
		scenario.situation,
		table = if moves.is_empty() {
			"no move has been made".to_string()
		} else {
			moves_table(moves)
		},
	);
	let tool = RegisteredTool::from_tool(Rule { slot: slot.clone() });
	let run = SideRun {
		label: Cow::Borrowed("white-cell"),
		instructions,
		prompt,
		model: None,
		limits: SubagentRunLimits {
			max_turns: SIDE_MAX_TURNS,
			max_tokens: Some(SIDE_MAX_TOKENS),
			max_cost_usd,
		},
		tools: SIDE_TOOLS.iter().map(|name| Cow::Borrowed(*name)).collect(),
		end_tool: EndTool::Rule { tool },
	};
	let outcome = runner.run_side(run).await;
	let filed = slot.filed_len();
	if filed >= pending.len() {
		Ok(())
	} else {
		Err(format!(
			"the run ended with {filed} of {} moves ruled: {}",
			pending.len(),
			if outcome.note.is_empty() {
				"the run ended without ruling every move".to_string()
			} else {
				outcome.note.clone()
			}
		))
	}
}

/// Rule the table in hand: the white cell is tried, a run that ends short is tried once more,
/// and a second short run is a sentence for the caller to show. Every ruling that lands goes to
/// `handle` even when the run came up short, so the user is asked again only for what is left.
pub(crate) async fn rule_the_table<R: SideRunner>(
	scenario: &Scenario,
	moves: &[StoredMove],
	pending: Vec<i64>,
	handle: &super::GameHandle,
	runner: &R,
	max_cost_usd: Option<f64>,
) -> Result<usize, String> {
	if pending.is_empty() {
		return Ok(0);
	}
	let mut handed = 0usize;
	let mut last = String::new();
	for _ in 0..2 {
		let slot = RulingSlot::new(pending.clone());
		match run_white_cell(
			scenario,
			moves,
			&pending,
			slot.clone(),
			runner,
			max_cost_usd,
		)
		.await
		{
			Ok(()) => {
				let rulings = slot.take();
				let count = rulings.len();
				handle.submit_ruling_list(&rulings);
				return Ok(handed + count);
			}
			Err(error) => {
				let rulings = slot.take();
				handed += rulings.len();
				handle.submit_ruling_list(&rulings);
				last = error;
			}
		}
	}
	Err(format!(
		"the white cell ended short twice, and the table still wants you: {last}"
	))
}

#[cfg(test)]
mod tests {
	use super::super::{GameHandle, machine, side, spawn_game_with};
	use super::*;
	use crate::loop_v1::wargame::scenario::parse;
	use rig::tool::ToolContext;

	fn scenario() -> Scenario {
		parse(
			"title = \"The Test Strait\"\nturns = 2\nsituation = \"A strait and a convoy.\"\n\
			 ground_truth = \"The batteries are short.\"\n\
			 [sides.blue]\nname = \"Bluefleet\"\nobjective = \"Move it.\"\ncan = \"Ships.\"\n\
			 cannot = \"No strikes.\"\nprivate = \"Yours alone.\"\n\
			 [sides.red]\nname = \"Redmar\"\nobjective = \"Stop it.\"\ncan = \"Guns.\"\n\
			 cannot = \"No mines.\"\nprivate = \"Red's own.\"\n",
		)
		.expect("a valid scenario")
	}

	fn play(id: i64, outcome: &str) -> StoredMove {
		StoredMove {
			id,
			turn: 1,
			side_id: "blue".into(),
			intent: "Hold the flight.".into(),
			argument: "The givens give four hours.".into(),
			action: "The flight launches.".into(),
			outcome: outcome.into(),
			ruling: String::new(),
		}
	}

	/// A game handle to hand rulings to, on an idle game that asks for no move.
	fn handle(scenario: &Scenario) -> GameHandle {
		struct Inert;
		impl SideRunner for Inert {
			async fn run_side(&self, _run: SideRun) -> side::SideOutcome {
				side::SideOutcome::default()
			}
		}
		spawn_game_with(
			machine::GameSeed {
				scenario: scenario.clone(),
				slug: "test".into(),
				max_cost_usd: 1.0,
				spent: std::sync::Arc::new(std::sync::Mutex::new(0.0)),
				watch_minutes: 15,
			},
			None,
			Inert,
			None,
		)
		.0
	}

	/// A white cell that rules every move in its list, once each, by calling its `rule` tool
	/// the way the model would.
	struct Ruling(Vec<i64>);

	impl SideRunner for Ruling {
		async fn run_side(&self, run: SideRun) -> side::SideOutcome {
			let EndTool::Rule { tool } = run.end_tool else {
				panic!("the white cell ends in rule");
			};
			let mut ctx = ToolContext::default();
			for id in &self.0 {
				let _ = tool
					.execute(
						serde_json::json!({
							"move": id,
							"outcome": "ok",
							"reason": "stands on the givens",
						})
						.to_string(),
						&mut ctx,
					)
					.await;
			}
			side::SideOutcome {
				cost_usd: 0.01,
				note: String::new(),
			}
		}
	}

	/// A white cell that rules only the first move in its list, whatever it is asked.
	struct HalfRuled(Vec<i64>);

	impl SideRunner for HalfRuled {
		async fn run_side(&self, run: SideRun) -> side::SideOutcome {
			let EndTool::Rule { tool } = run.end_tool else {
				panic!("the white cell ends in rule");
			};
			let mut ctx = ToolContext::default();
			if let Some(id) = self.0.first() {
				let _ = tool
					.execute(
						serde_json::json!({
							"move": id,
							"outcome": "part",
							"reason": "half",
						})
						.to_string(),
						&mut ctx,
					)
					.await;
			}
			side::SideOutcome::default()
		}
	}

	#[tokio::test]
	async fn the_white_cell_rules_the_table_and_hands_the_rulings_over() {
		let scenario = scenario();
		let moves = vec![play(3, ""), play(4, "")];
		let count = rule_the_table(
			&scenario,
			&moves,
			vec![3, 4],
			&handle(&scenario),
			&Ruling(vec![3, 4]),
			None,
		)
		.await
		.expect("ruled");
		assert_eq!(count, 2);
	}

	#[tokio::test]
	async fn a_run_that_ends_short_is_tried_once_more_and_then_handed_back() {
		let scenario = scenario();
		let moves = vec![play(3, ""), play(4, "")];
		// Each try rules the table's first move, so a ruling lands even though the run
		// came up short, and the second try is the sentence the user reads.
		let error = rule_the_table(
			&scenario,
			&moves,
			vec![3, 4],
			&handle(&scenario),
			&HalfRuled(vec![3, 4]),
			None,
		)
		.await
		.expect_err("a twice-short white cell comes back to the user");
		assert!(error.contains("ended short twice"), "{error}");
		assert!(error.contains("ruled"), "{error}");
	}

	#[tokio::test]
	async fn a_table_with_nothing_pending_costs_nothing_and_rules_nothing() {
		let scenario = scenario();
		let count = rule_the_table(
			&scenario,
			&[],
			vec![],
			&handle(&scenario),
			&Ruling(vec![]),
			None,
		)
		.await
		.expect("nothing to rule");
		assert_eq!(count, 0);
	}

	#[tokio::test]
	async fn the_prompt_holds_the_truth_the_sides_and_the_table_but_no_private_brief() {
		let scenario = scenario();
		let moves = vec![play(3, "")];
		let slot = RulingSlot::new(vec![3]);
		let seen = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
		struct Spy(std::sync::Arc<std::sync::Mutex<String>>);
		impl SideRunner for Spy {
			async fn run_side(&self, run: SideRun) -> side::SideOutcome {
				*self.0.lock().unwrap() = format!("{}{}", run.instructions, run.prompt);
				side::SideOutcome::default()
			}
		}
		let _ = run_white_cell(&scenario, &moves, &[3], slot, &Spy(seen.clone()), None).await;
		let said = seen.lock().unwrap().clone();
		assert!(said.contains("The batteries are short."), "{said}");
		assert!(said.contains("may not: No mines."), "{said}");
		assert!(said.contains("#3"), "{said}");
		assert!(said.contains("not yet ruled"), "{said}");
		assert!(
			!said.contains("Yours alone"),
			"a side's private brief never reaches the white cell: {said}"
		);
		assert!(said.contains("you score no side"), "{said}");
	}
}
