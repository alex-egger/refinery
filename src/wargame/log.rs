//! The game's log as a person reads it: title, sides, a table a turn, and the after-action
//! analysis beside it. Together they are `wargames/<slug>-<date>.md` in the workspace.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::memory::Store;

use crate::memory::{GameRow, StoredMove, StoredSide};

/// The log of one game as Markdown. A private note is never in it: only the side that wrote one
/// saw it, through its own prompt.
pub(crate) fn render(game: &GameRow, sides: &[StoredSide], moves: &[StoredMove]) -> String {
	let mut out = format!("# {}\n\n", game.title);
	let stopped = if game.finished_at.is_empty() {
		"in play".to_string()
	} else if game.stop_reason.is_empty() {
		"finished".to_string()
	} else {
		game.stop_reason.clone()
	};
	out.push_str(&format!(
		"*game #{}, from `{}`, started {}, {} · recorded cost ${:.4} of a ${:.2} cap*\n\n",
		game.id,
		game.slug,
		crate::memory::date_of(&game.started_at).unwrap_or(&game.started_at),
		stopped,
		game.cost_usd,
		game.max_cost_usd,
	));
	out.push_str("## Sides\n\n");
	for side in sides {
		out.push_str(&format!(
			"- **{}** (`{}`) — {}\n  may argue with: {}\n  may not: {}\n",
			side.name, side.side_id, side.objective, side.can, side.cannot,
		));
	}
	if moves.is_empty() {
		out.push_str("\nNo move has been made.\n");
	} else {
		let mut turn = 0;
		for play in moves {
			if play.turn != turn {
				turn = play.turn;
				out.push_str(&format!("\n## Turn {turn}\n\n"));
				out.push_str("| # | Side | Intent | Ruling |\n|---|---|---|---|\n");
			}
			let ruling = match (play.outcome.as_str(), play.ruling.as_str()) {
				("", _) => "not yet ruled".to_string(),
				(word, "") => word.to_string(),
				(word, reason) => format!("{word} — {reason}"),
			};
			out.push_str(&format!(
				"| {} | {} | {} | {} |\n",
				play.id,
				play.side_id,
				first_line(&play.intent),
				first_line(&ruling),
			));
		}
		out.push_str("\nThe moves in full:\n");
		for play in moves {
			out.push_str(&format!(
				"\n- **#{} · {} · turn {}** — intent: {}\n  action: {}\n  argument: {}\n",
				play.id, play.side_id, play.turn, play.intent, play.action, play.argument,
			));
			if !play.outcome.is_empty() && !play.ruling.is_empty() {
				out.push_str(&format!("  ruled {} — {}\n", play.outcome, play.ruling));
			}
		}
	}
	if !game.analysis.is_empty() {
		out.push_str("\n## After action\n\n");
		out.push_str(&game.analysis);
	}
	out
}

/// The file a played game is written to: `wargames/<slug>-<date>.md` under `root`.
pub(crate) fn markdown_path(root: &Path, game: &GameRow) -> PathBuf {
	let date = crate::memory::date_of(&game.started_at).unwrap_or("undated");
	root.join("wargames")
		.join(format!("{}-{}.md", game.slug, date))
}

/// Render `game` whole and write it to its file in the workspace, and give the path back.
pub(crate) async fn write_game_file(
	store: &Arc<Store>,
	game: &GameRow,
	root: &Path,
) -> std::io::Result<PathBuf> {
	let path = markdown_path(root, game);
	export_game_file(store, game, &path).await?;
	Ok(path)
}

/// The whole log of one game, rendered from the store and written to `path`: the work the
/// command line's `export` and the TUI's `/game export` share.
pub(crate) async fn export_game_file(
	store: &Arc<Store>,
	game: &GameRow,
	path: &Path,
) -> std::io::Result<()> {
	let text = render_game(store, game).await;
	if let Some(dir) = path.parent()
		&& !dir.as_os_str().is_empty()
	{
		std::fs::create_dir_all(dir)?;
	}
	std::fs::write(path, text)
}

/// The whole log of one game, rendered from the store: what `show` prints and `export` writes.
pub(crate) async fn render_game(store: &Arc<Store>, game: &GameRow) -> String {
	let sides = store.game_sides(game.id).await.unwrap_or_default();
	let moves = store.game_moves(game.id).await.unwrap_or_default();
	render(game, &sides, &moves)
}

/// The first line of a piece of a move, for the table's row.
fn first_line(text: &str) -> String {
	let line = text.lines().next().unwrap_or("").trim();
	let mut cut: String = line.chars().take(72).collect();
	if line.chars().count() > 72 {
		cut.push('…');
	}
	cut
}

#[cfg(test)]
mod tests;
