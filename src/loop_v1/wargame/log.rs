//! The game's log as a person reads it: title, sides, a table a turn, and the after-action
//! analysis beside it. Together they are `wargames/<slug>-<date>.md` in the workspace.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::loop_v1::memory::Store;

use crate::loop_v1::memory::{GameRow, StoredMove, StoredSide};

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
		crate::loop_v1::memory::date_of(&game.started_at).unwrap_or(&game.started_at),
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
	let date = crate::loop_v1::memory::date_of(&game.started_at).unwrap_or("undated");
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
mod tests {
	use super::*;

	fn game() -> GameRow {
		GameRow {
			id: 3,
			slug: "strait".into(),
			title: "The Strait of Vell".into(),
			situation: "A strait and a convoy.".into(),
			turns: 2,
			max_cost_usd: 1.0,
			started_at: "2026-12-05T10:00:00Z".into(),
			finished_at: "2026-12-05T10:40:00Z".into(),
			stop_reason: "played out".into(),
			cost_usd: 0.41,
			analysis: String::new(),
		}
	}

	fn side(id: &str, name: &str) -> StoredSide {
		StoredSide {
			side_id: id.into(),
			name: name.into(),
			objective: "Win the strait.".into(),
			can: "Its givens.".into(),
			cannot: "Nothing outside them.".into(),
			label: id.into(),
		}
	}

	fn play(
		id: i64,
		turn: i64,
		side: &str,
		intent: &str,
		outcome: &str,
		ruling: &str,
	) -> StoredMove {
		StoredMove {
			id,
			turn,
			side_id: side.into(),
			intent: intent.into(),
			argument: "argued from the givens".into(),
			action: "something shown on a film".into(),
			outcome: outcome.into(),
			ruling: ruling.into(),
		}
	}

	#[test]
	fn the_log_carries_the_title_the_sides_and_a_table_a_turn() {
		let text = render(
			&game(),
			&[side("nordmark", "Nordmark"), side("suthland", "Suthland")],
			&[
				play(
					1,
					1,
					"nordmark",
					"Find the convoy early.",
					"ok",
					"stands on the givens",
				),
				play(
					2,
					1,
					"suthland",
					"Launch the flight early.",
					"part",
					"half the flight",
				),
				play(
					3,
					2,
					"nordmark",
					"Approve from the battery.",
					"fail",
					"the givens hold the authority at the district",
				),
			],
		);
		assert!(text.starts_with("# The Strait of Vell"), "{text}");
		assert!(text.contains("**Nordmark** (`nordmark`)"), "{text}");
		assert!(text.contains("## Turn 1"), "{text}");
		assert!(text.contains("## Turn 2"), "{text}");
		assert!(
			text.contains(
				"| 1 | nordmark | Find the convoy early. | ok — stands on the givens |"
			),
			"{text}"
		);
		assert!(
			text.contains(
				"| 2 | suthland | Launch the flight early. | part — half the flight |"
			),
			"{text}"
		);
		assert!(
			text.contains("ruled fail — the givens hold the authority"),
			"{text}"
		);
		// A game's log carries no private note and no ground truth.
		assert!(!text.contains("private"), "{text}");
		assert!(text.contains("played out"), "{text}");
		assert!(text.contains("$0.4100"), "{text}");
	}

	#[test]
	fn an_unruled_move_and_an_early_game_read_plainly() {
		let early = render(&game(), &[side("a", "A")], &[]);
		assert!(early.contains("No move has been made."), "{early}");
		let waiting = render(
			&game(),
			&[side("a", "A")],
			&[play(4, 1, "a", "Move.", "", "")],
		);
		assert!(waiting.contains("not yet ruled"), "{waiting}");
	}

	#[test]
	fn the_markdown_file_is_named_from_the_slug_and_the_day() {
		let path = markdown_path(Path::new("/work"), &game());
		assert_eq!(path, Path::new("/work/wargames/strait-2026-12-05.md"));
	}

	#[test]
	fn the_analysis_lands_at_the_end_when_it_is_there() {
		let mut with = game();
		with.analysis = "### Decision points\n- One.\n".into();
		let text = render(&with, &[], &[]);
		assert!(text.contains("## After action"), "{text}");
		assert!(text.ends_with("- One.\n"), "{text}");
	}
}
