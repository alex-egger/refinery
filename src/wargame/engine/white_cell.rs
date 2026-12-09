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

use crate::wargame::{
	briefing::{SIDE_TOOLS, moves_table},
	scenario::Scenario,
	tools::{Rule, RulingSlot},
};
use crate::{budget::SubagentRunLimits, memory::StoredMove, skills};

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
mod tests;
