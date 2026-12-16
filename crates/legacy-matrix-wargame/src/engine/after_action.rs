//! The after-action leaf: one briefed run over the whole log that writes the analysis
//! and the indicators through its `write_analysis` tool.

use std::borrow::Cow;
use std::sync::Arc;

use rig::tool::RegisteredTool;

use crate::{
	briefing::{SIDE_RULES, SideLine, moves_table, sides_block},
	tools::{AnalysisSlot, WriteAnalysis},
};
use refinery_memory::{Analysis, GameRow, Store};

use super::side::{EndTool, SideRun, SideRunner, Spend};
use refinery_base::Error;
use refinery_base::error::Context as _;

/// The after-action leaf: one briefed run over the whole log that writes the analysis and the
/// indicators through its `write_analysis` tool. `slot` is made by the caller, so a test can
/// fill it with a fake runner; the leaf's answer never reaches a side. What the leaf spent comes
/// back with the analysis, so the game's figure and its cap count it.
pub(crate) async fn run_after_action<R: SideRunner>(
	store: Arc<Store>,
	game: &GameRow,
	slot: AnalysisSlot,
	runner: &R,
	max_cost_usd: Option<f64>,
	max_tokens: Option<u64>,
) -> Result<(Analysis, Spend), Error> {
	let sides = store.game_sides(game.id).await.unwrap_or_default();
	let moves = store.game_moves(game.id).await.unwrap_or_default();
	let log = moves_table(&moves);
	let lines: Vec<SideLine<'_>> = sides.iter().map(SideLine::from).collect();
	let who = sides_block(&lines, false);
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
		game.title, game.slug, game.turns, who,
	);
	let tool = RegisteredTool::from_tool(WriteAnalysis { slot: slot.clone() });
	let run = SideRun::leaf(
		Cow::Borrowed("analyst"),
		instructions,
		prompt,
		EndTool::Analysis { tool },
	)
	.with_cost_cap(max_cost_usd)
	.with_token_cap(max_tokens);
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
	store
		.store_analysis(game.id, &analysis)
		.await
		.explained(|error| format!("the analysis could not be kept ({error})"))?;
	Ok((analysis, outcome.spend))
}
