//! The game's log as a person reads it: title, sides, a table a turn, and the after-action
//! analysis beside it. Together they are `wargames/<slug>-<date>-<id>.md` in the workspace.
//! The same log is also written as JSON, for a tool to read rather than a person.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::{Number, Value, json};

use refinery_memory::Store;

use crate::briefing::{MOVES_TABLE_HEAD, SideLine, move_row, ruling_text, sides_block};
use refinery_memory::{GameRow, StoredMove, StoredSide};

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
	// What answered the leaves that named no model of their own, when the game was played after
	// that was kept. A game played before it says nothing rather than guessing one.
	let on_model = if game.model.is_empty() {
		String::new()
	} else {
		format!(" · model `{}`", game.model)
	};
	out.push_str(&format!(
		"*game #{}, from `{}`, started {}, {}{} · recorded cost ${:.4} of a ${:.2} cap*\n\n",
		game.id,
		game.slug,
		refinery_memory::date_of(&game.started_at).unwrap_or(&game.started_at),
		stopped,
		on_model,
		game.cost_usd,
		game.max_cost_usd,
	));
	out.push_str("## Sides\n\n");
	let lines: Vec<SideLine<'_>> = sides.iter().map(SideLine::from).collect();
	out.push_str(&sides_block(&lines, true));
	if moves.is_empty() {
		out.push_str("\nNo move has been made.\n");
	} else {
		let mut turn = 0;
		for play in moves {
			if play.turn != turn {
				turn = play.turn;
				out.push_str(&format!("\n## Turn {turn}\n\n"));
				out.push_str(MOVES_TABLE_HEAD);
			}
			out.push_str(&move_row(play));
		}
		out.push_str("\nThe moves in full:\n");
		for play in moves {
			out.push_str(&format!(
				"\n- **#{} · {} · turn {}** — intent: {}\n  action: {}\n  argument: {}\n",
				play.id, play.side_id, play.turn, play.intent, play.action, play.argument,
			));
			if !play.outcome.is_empty() {
				out.push_str(&format!("  ruled {}\n", ruling_text(play)));
			}
		}
	}
	if !game.analysis.is_empty() {
		out.push_str("\n## After action\n\n");
		out.push_str(&game.analysis);
	}
	out
}

/// What a JSON export names itself, so a reader knows what it holds before it reads further.
const JSON_FORMAT: &str = "refinery.wargame.log";
/// The shape's version. A reader that does not know this version should refuse it rather than
/// guess at a field.
const JSON_VERSION: u64 = 1;

/// The log of one game as JSON: the same log [`render`] writes, for a tool to read. A private
/// note is never in it and neither is the scenario's ground truth, because the log never held
/// them. A cost that is not a finite number of dollars reads as `null`: JSON carries neither
/// NaN nor infinity, and one such figure should not cost the whole export. The model that
/// answered the game, and each of its sides, is carried beside it: `null` for a game played
/// before that was kept.
pub(crate) fn json_value(game: &GameRow, sides: &[StoredSide], moves: &[StoredMove]) -> Value {
	json!({
		"format": JSON_FORMAT,
		"version": JSON_VERSION,
		"game": {
			"id": game.id,
			"slug": game.slug,
			"title": game.title,
			"situation": game.situation,
			"turns": game.turns,
			"max_cost_usd": dollars(game.max_cost_usd),
			"started_at": game.started_at,
			"finished_at": game.finished_at,
			"status": status(game),
			"stop_reason": game.stop_reason,
			"cost_usd": dollars(game.cost_usd),
			"model": model_or_null(&game.model),
			"analysis": game.analysis,
		},
		"sides": sides
			.iter()
			.map(|side| {
				json!({
					"id": side.side_id,
					"name": side.name,
					"objective": side.objective,
					"can": side.can,
					"cannot": side.cannot,
					"model": model_or_null(&side.model),
				})
			})
			.collect::<Vec<_>>(),
		"moves": moves
			.iter()
			.map(|play| {
				json!({
					"id": play.id,
					"turn": play.turn,
					"side_id": play.side_id,
					"intent": play.intent,
					"argument": play.argument,
					"action": play.action,
					"outcome": play.outcome,
					"ruling": play.ruling,
				})
			})
			.collect::<Vec<_>>(),
	})
}

/// A number of dollars as JSON, or `null` when it is not a finite number.
fn dollars(value: f64) -> Value {
	Number::from_f64(value).map_or(Value::Null, Value::Number)
}

/// A model's name as JSON, or `null` when it was not kept: a game played before the model was
/// recorded reads as one that says nothing about it, not as a model named ``.
fn model_or_null(name: &str) -> Value {
	if name.is_empty() {
		Value::Null
	} else {
		Value::String(name.to_string())
	}
}

/// How the game stands: `in_play` until its row is closed, `finished` once it is. Why it
/// closed, when it says, is `stop_reason` in the game's own words.
fn status(game: &GameRow) -> &'static str {
	if game.finished_at.is_empty() {
		"in_play"
	} else {
		"finished"
	}
}

/// Whether a path names a JSON file: an export written there is the structured log, and one
/// written anywhere else is the Markdown a person reads.
pub fn is_json_path(path: &Path) -> bool {
	path.extension()
		.is_some_and(|extension| extension.eq_ignore_ascii_case("json"))
}

/// The file a played game is written to: `wargames/<slug>-<date>-<id>.md` under `root`. The
/// game's own number is in the name, so two games of one scenario on one day each keep a file
/// instead of the second writing over the first.
pub fn markdown_path(root: &Path, game: &GameRow) -> PathBuf {
	let date = refinery_memory::date_of(&game.started_at).unwrap_or("undated");
	root.join("wargames")
		.join(format!("{}-{}-{}.md", game.slug, date, game.id))
}

/// Render `game` whole and write it to its file in the workspace, and give the path back.
pub fn write_game_file<'a>(
	store: &'a Arc<Store>,
	game: &'a GameRow,
	root: &'a Path,
) -> refinery_base::BoxedFuture<'a, std::io::Result<PathBuf>> {
	std::boxed::Box::pin(write_game_file_chain(store, game, root))
}

async fn write_game_file_chain(
	store: &Arc<Store>,
	game: &GameRow,
	root: &Path,
) -> std::io::Result<PathBuf> {
	let path = markdown_path(root, game);
	export_game_file(store, game, &path).await?;
	Ok(path)
}

/// The whole log of one game, rendered from the store and written to `path`: the work the
/// command line's `export` and the TUI's `/game export` share. A `.json` path gets the
/// structured log; any other path gets the Markdown.
pub fn export_game_file<'a>(
	store: &'a Arc<Store>,
	game: &'a GameRow,
	path: &'a Path,
) -> refinery_base::BoxedFuture<'a, std::io::Result<()>> {
	std::boxed::Box::pin(export_game_file_chain(store, game, path))
}

async fn export_game_file_chain(
	store: &Arc<Store>,
	game: &GameRow,
	path: &Path,
) -> std::io::Result<()> {
	let text = if is_json_path(path) {
		render_game_json(store, game).await?
	} else {
		render_game(store, game).await
	};
	if let Some(dir) = path.parent()
		&& !dir.as_os_str().is_empty()
	{
		std::fs::create_dir_all(dir)?;
	}
	std::fs::write(path, text)
}

/// The whole log of one game, rendered from the store: what `show` prints and `export` writes.
pub fn render_game<'a>(
	store: &'a Arc<Store>,
	game: &'a GameRow,
) -> refinery_base::BoxedFuture<'a, String> {
	std::boxed::Box::pin(render_game_chain(store, game))
}

async fn render_game_chain(store: &Arc<Store>, game: &GameRow) -> String {
	let sides = store.game_sides(game.id).await.unwrap_or_default();
	let moves = store.game_moves(game.id).await.unwrap_or_default();
	render(game, &sides, &moves)
}

/// The whole log of one game as JSON text, rendered from the store: what `show --json`
/// prints and an export to a `.json` file writes.
pub fn render_game_json<'a>(
	store: &'a Arc<Store>,
	game: &'a GameRow,
) -> refinery_base::BoxedFuture<'a, std::io::Result<String>> {
	std::boxed::Box::pin(render_game_json_chain(store, game))
}

async fn render_game_json_chain(
	store: &Arc<Store>,
	game: &GameRow,
) -> std::io::Result<String> {
	let sides = store.game_sides(game.id).await.unwrap_or_default();
	let moves = store.game_moves(game.id).await.unwrap_or_default();
	serde_json::to_string_pretty(&json_value(game, &sides, &moves))
		.map_err(std::io::Error::other)
}

#[cfg(test)]
mod tests;
