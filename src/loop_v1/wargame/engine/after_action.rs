//! The after-action leaf: one briefed run over the whole log that writes the analysis
//! and the indicators through its `write_analysis` tool.

use std::borrow::Cow;
use std::sync::Arc;

use rig::tool::RegisteredTool;

use crate::loop_v1::wargame::{
	briefing::{SIDE_RULES, SIDE_TOOLS, moves_table},
	tools::{AnalysisSlot, WriteAnalysis},
};
use crate::loop_v1::{
	budget::SubagentRunLimits,
	memory::{Analysis, GameRow, Store},
};

use super::side::{EndTool, SideRun, SideRunner};
use super::{SIDE_MAX_TOKENS, SIDE_MAX_TURNS};

/// The after-action leaf: one briefed run over the whole log that writes the analysis and the
/// indicators through its `write_analysis` tool. `slot` is made by the caller, so a test can
/// fill it with a fake runner; the leaf's answer never reaches a side.
pub(crate) async fn run_after_action<R: SideRunner>(
	store: Arc<Store>,
	game: &GameRow,
	slot: AnalysisSlot,
	runner: &R,
) -> Result<Analysis, String> {
	let sides = store.game_sides(game.id).await.unwrap_or_default();
	let moves = store.game_moves(game.id).await.unwrap_or_default();
	let log = moves_table(&moves);
	let mut who = String::new();
	for side in &sides {
		who.push_str(&format!(
			"- {} (`{}`): {}\n  may argue with: {}\n  may not: {}\n",
			side.name, side.side_id, side.objective, side.can, side.cannot,
		));
	}
	let instructions = format!(
		"You are the after-action leaf of the played matrix game `{}`. Read the log you are \
		 handed and write what the game teaches: the decision points it turned on, the \
		 assumptions each side held that broke, and the indicators to watch next time, each \
		 with a query when one can be run.\n\n\
		 You end your run by calling `write_analysis` once. {}",
		game.title, SIDE_RULES,
	);
	let prompt = format!(
		"The game `{}` (from `{}`, {} turns planned) has been played. Its sides:\n\n{}\n\
		 The moves and the rulings:\n\n{log}\nWrite the analysis with `write_analysis`.",
		game.title, game.slug, game.turns, who
	);
	let tool = RegisteredTool::from_tool(WriteAnalysis { slot: slot.clone() });
	let run = SideRun {
		label: Cow::Borrowed("analyst"),
		turn: 0,
		instructions,
		prompt,
		model: None,
		limits: SubagentRunLimits {
			max_turns: SIDE_MAX_TURNS,
			max_tokens: Some(SIDE_MAX_TOKENS),
			max_cost_usd: None,
		},
		tools: SIDE_TOOLS.iter().map(|name| Cow::Borrowed(*name)).collect(),
		end_tool: EndTool::Analysis {
			tool,
			slot: slot.clone(),
		},
	};
	let outcome = runner.run_side(run).await;
	let analysis = slot
		.0
		.lock()
		.unwrap_or_else(|error| error.into_inner())
		.take()
		.ok_or_else(|| {
			format!(
				"the after-action leaf wrote no analysis: {}",
				if outcome.note.is_empty() {
					"the run ended without calling write_analysis"
				} else {
					&outcome.note
				}
			)
		})?;
	let _ = store.store_analysis(game.id, &analysis).await;
	Ok(analysis)
}
