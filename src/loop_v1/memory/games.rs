//! The games: a played wargame's rows in the memory file — the game, its sides, its turns, the
//! moves with their rulings, and the indicators the after-action leaf wrote.
//!
//! Nothing here holds a prompt or a reply: a move is the argument a side chose to make, a ruling
//! is the referee's word on it. The ground truth of a scenario is never written, because it
//! never reaches a side; a side's private brief is written once for the analysis and is never
//! read back through these reads.

use super::{Store, now};

/// The analysis of a played game, as the after-action leaf wrote it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Analysis {
	pub(crate) decision_points: Vec<String>,
	pub(crate) broken_assumptions: Vec<BrokenAssumption>,
	pub(crate) indicators: Vec<Indicator>,
}

/// An assumption a side held that broke, with the side that held it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BrokenAssumption {
	pub(crate) side_id: String,
	pub(crate) assumption: String,
}

/// An indicator for the next game: something observable that an assumption rested on. One that
/// can be given a query carries `query`, and becomes a watch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Indicator {
	pub(crate) text: String,
	pub(crate) side_id: String,
	pub(crate) query: String,
}

/// One move as it is stored, with its number and its ruling. The private note a side filed is
/// never read back here: it went to that side alone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StoredMove {
	pub(crate) id: i64,
	pub(crate) turn: i64,
	pub(crate) side_id: String,
	pub(crate) intent: String,
	pub(crate) argument: String,
	pub(crate) action: String,
	pub(crate) outcome: String,
	/// The referee's reason, empty until ruled.
	pub(crate) ruling: String,
}

/// One side as the log shows it. Its private brief is written once and never read back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StoredSide {
	pub(crate) side_id: String,
	pub(crate) name: String,
	pub(crate) objective: String,
	pub(crate) can: String,
	pub(crate) cannot: String,
	/// The name the ledger records this side's calls under.
	pub(crate) label: String,
}

/// A played game, as `list` and `show` name it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct GameRow {
	pub(crate) id: i64,
	pub(crate) slug: String,
	pub(crate) title: String,
	pub(crate) situation: String,
	pub(crate) turns: i64,
	pub(crate) max_cost_usd: f64,
	pub(crate) started_at: String,
	pub(crate) finished_at: String,
	pub(crate) stop_reason: String,
	pub(crate) cost_usd: f64,
	/// What the after-action leaf wrote, empty until it ran.
	pub(crate) analysis: String,
}

/// A word the referee rules with: `ok`, `part` or `fail`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RulingWord {
	Ok,
	Part,
	Fail,
}

impl RulingWord {
	/// The word a ruling line takes, and the only ones.
	pub(crate) fn parse(word: &str) -> Option<Self> {
		match word.trim().to_ascii_lowercase().as_str() {
			"ok" => Some(Self::Ok),
			"part" => Some(Self::Part),
			"fail" => Some(Self::Fail),
			_ => None,
		}
	}

	pub(crate) fn name(self) -> &'static str {
		match self {
			Self::Ok => "ok",
			Self::Part => "part",
			Self::Fail => "fail",
		}
	}
}

/// The arguments of a new game's row.
pub(crate) struct NewGame<'a> {
	pub(crate) slug: &'a str,
	pub(crate) title: &'a str,
	pub(crate) situation: &'a str,
	pub(crate) turns: usize,
	pub(crate) max_cost_usd: f64,
}

/// One side to write when a game opens.
pub(crate) struct NewSide<'a> {
	pub(crate) side_id: &'a str,
	pub(crate) name: &'a str,
	pub(crate) objective: &'a str,
	pub(crate) can: &'a str,
	pub(crate) cannot: &'a str,
	pub(crate) private_brief: &'a str,
	pub(crate) model: &'a str,
	pub(crate) label: &'a str,
}

/// The arguments of a new move's row.
pub(crate) struct NewMove<'a> {
	pub(crate) game_id: i64,
	pub(crate) turn: usize,
	pub(crate) side_id: &'a str,
	pub(crate) intent: &'a str,
	pub(crate) argument: &'a str,
	pub(crate) action: &'a str,
}

impl Store {
	/// Open a game: its row and one row per side. The game's number comes back.
	pub(crate) async fn start_game(
		&self,
		game: &NewGame<'_>,
		sides: &[NewSide<'_>],
	) -> sqlx::Result<i64> {
		let mut tx = self.pool.begin().await?;
		let kept = sqlx::query!(
			r#"INSERT INTO games (slug, title, situation, turns, max_cost_usd, started_at)
			   VALUES (?1, ?2, ?3, ?4, ?5, ?6)
			   RETURNING id AS "id!""#,
			game.slug,
			game.title,
			game.situation,
			game.turns as i64,
			game.max_cost_usd,
			now()
		)
		.fetch_one(&mut *tx)
		.await?;
		for side in sides {
			sqlx::query!(
				r#"INSERT INTO game_sides (game_id, side_id, name, objective, can, cannot,
				                          private_brief, model, label)
				   VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)"#,
				kept.id,
				side.side_id,
				side.name,
				side.objective,
				side.can,
				side.cannot,
				side.private_brief,
				side.model,
				side.label,
			)
			.execute(&mut *tx)
			.await?;
		}
		tx.commit().await?;
		Ok(kept.id)
	}

	/// Mark a turn as begun.
	pub(crate) async fn start_turn(&self, game_id: i64, turn: usize) -> sqlx::Result<()> {
		sqlx::query!(
			r#"INSERT INTO game_turns (game_id, turn, started_at) VALUES (?1, ?2, ?3)"#,
			game_id,
			turn as i64,
			now()
		)
		.execute(&self.pool)
		.await?;
		Ok(())
	}

	/// Store a move as it was argued, and return its number: the number a ruling line names.
	pub(crate) async fn add_move(&self, play: &NewMove<'_>) -> sqlx::Result<i64> {
		let kept = sqlx::query!(
			r#"INSERT INTO game_moves (game_id, turn, side_id, intent, argument, action, made_at)
			   VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
			   RETURNING id AS "id!""#,
			play.game_id,
			play.turn as i64,
			play.side_id,
			play.intent,
			play.argument,
			play.action,
			now()
		)
		.fetch_one(&self.pool)
		.await?;
		Ok(kept.id)
	}

	/// The referee's word on one move. Only a move with no ruling yet takes one, so a late
	/// second ruling cannot overwrite the first.
	pub(crate) async fn rule_move(
		&self,
		move_id: i64,
		word: RulingWord,
		reason: &str,
	) -> sqlx::Result<bool> {
		let taken = sqlx::query!(
			r#"UPDATE game_moves SET outcome = ?2, ruling = ?3
			   WHERE id = ?1 AND outcome = ''"#,
			move_id,
			word.name(),
			reason
		)
		.execute(&self.pool)
		.await?;
		Ok(taken.rows_affected() == 1)
	}

	/// Close a played game: why it stopped, and what it is recorded as having cost.
	pub(crate) async fn finish_game(
		&self,
		game_id: i64,
		stop_reason: &str,
		cost_usd: f64,
	) -> sqlx::Result<()> {
		sqlx::query!(
			r#"UPDATE games SET finished_at = ?2, stop_reason = ?3, cost_usd = ?4
			   WHERE id = ?1"#,
			game_id,
			now(),
			stop_reason,
			cost_usd
		)
		.execute(&self.pool)
		.await?;
		Ok(())
	}

	/// The moves of one game, in turn order.
	pub(crate) async fn game_moves(&self, game_id: i64) -> sqlx::Result<Vec<StoredMove>> {
		sqlx::query_as!(
			StoredMove,
			r#"SELECT id, turn, side_id, intent, argument, action, outcome, ruling
			   FROM game_moves WHERE game_id = ?1 ORDER BY id"#,
			game_id
		)
		.fetch_all(&self.pool)
		.await
	}

	/// The sides of one game, in file order. No private brief comes back.
	pub(crate) async fn game_sides(&self, game_id: i64) -> sqlx::Result<Vec<StoredSide>> {
		sqlx::query_as!(
			StoredSide,
			r#"SELECT side_id, name, objective, can, cannot, label
			   FROM game_sides WHERE game_id = ?1 ORDER BY id"#,
			game_id
		)
		.fetch_all(&self.pool)
		.await
	}

	/// The games of this workspace, latest first.
	pub(crate) async fn recent_games(&self, limit: usize) -> sqlx::Result<Vec<GameRow>> {
		sqlx::query_as!(
			GameRow,
			r#"SELECT id, slug, title, situation, turns, max_cost_usd, started_at, finished_at,
			      stop_reason, cost_usd, analysis
			   FROM games ORDER BY id DESC LIMIT ?1"#,
			limit as i64
		)
		.fetch_all(&self.pool)
		.await
	}

	/// One game by its number.
	pub(crate) async fn game_by_id(&self, game_id: i64) -> sqlx::Result<Option<GameRow>> {
		sqlx::query_as!(
			GameRow,
			r#"SELECT id, slug, title, situation, turns, max_cost_usd, started_at, finished_at,
			      stop_reason, cost_usd, analysis
			   FROM games WHERE id = ?1"#,
			game_id
		)
		.fetch_optional(&self.pool)
		.await
	}

	/// The latest game played from `slug`.
	pub(crate) async fn latest_game_by_slug(
		&self,
		slug: &str,
	) -> sqlx::Result<Option<GameRow>> {
		sqlx::query_as!(
			GameRow,
			r#"SELECT id, slug, title, situation, turns, max_cost_usd, started_at, finished_at,
			      stop_reason, cost_usd, analysis
			   FROM games WHERE slug = ?1 ORDER BY id DESC LIMIT 1"#,
			slug
		)
		.fetch_optional(&self.pool)
		.await
	}

	/// Store what the after-action leaf wrote, and its indicators.
	pub(crate) async fn store_analysis(
		&self,
		game_id: i64,
		analysis: &Analysis,
	) -> sqlx::Result<()> {
		let mut tx = self.pool.begin().await?;
		let mut text = String::from("### Decision points\n");
		for point in &analysis.decision_points {
			text.push_str(&format!("- {point}\n"));
		}
		if !analysis.broken_assumptions.is_empty() {
			text.push_str("\n### Assumptions that broke\n");
			for held in &analysis.broken_assumptions {
				text.push_str(&format!("- **{}**: {}\n", held.side_id, held.assumption));
			}
		}
		sqlx::query!(
			r#"UPDATE games SET analysis = ?2 WHERE id = ?1"#,
			game_id,
			text
		)
		.execute(&mut *tx)
		.await?;
		for indicator in &analysis.indicators {
			sqlx::query!(
				r#"INSERT INTO game_indicators (game_id, side_id, turn, text, query)
				   VALUES (?1, ?2, 0, ?3, ?4)"#,
				game_id,
				indicator.side_id,
				indicator.text,
				indicator.query,
			)
			.execute(&mut *tx)
			.await?;
		}
		tx.commit().await
	}

	/// The indicators of one game that can be handed to a watch: rows with a query to run.
	///
	/// This is the seam the `watch` tool takes when it lands: a game's indicators that can be
	/// given a query, ready to become watch entries. Nothing calls it yet; the watch step does.
	pub(crate) async fn indicators_for_watch(
		&self,
		game_id: i64,
	) -> sqlx::Result<Vec<Indicator>> {
		sqlx::query_as!(
			Indicator,
			r#"SELECT text, side_id, query FROM game_indicators
			   WHERE game_id = ?1 AND query != '' ORDER BY id"#,
			game_id
		)
		.fetch_all(&self.pool)
		.await
	}
}

#[cfg(test)]
mod tests {
	use sqlx::SqlitePool;

	use super::*;

	fn store(pool: SqlitePool) -> Store {
		Store::on(pool, "/work")
	}

	fn sides() -> Vec<NewSide<'static>> {
		vec![
			NewSide {
				side_id: "blue",
				name: "Bluefleet",
				objective: "Move the convoy.",
				can: "Six escorts.",
				cannot: "No strikes ashore.",
				private_brief: "Your aircraft are short on hours.",
				model: "",
				label: "blue",
			},
			NewSide {
				side_id: "red",
				name: "Redmar",
				objective: "Stop the convoy.",
				can: "Shore guns.",
				cannot: "No mines.",
				private_brief: "You know the convoy sails at dawn.",
				model: "",
				label: "red",
			},
		]
	}

	#[sqlx::test]
	async fn a_game_is_written_moved_ruled_and_read_back(pool: SqlitePool) {
		let store = store(pool);
		let game_id = store
			.start_game(
				&NewGame {
					slug: "strait",
					title: "The Strait of Vell",
					situation: "A strait and a convoy.",
					turns: 3,
					max_cost_usd: 1.0,
				},
				&sides(),
			)
			.await
			.expect("started");
		store.start_turn(game_id, 1).await.expect("a turn");
		let blue_move = store
			.add_move(&NewMove {
				game_id,
				turn: 1,
				side_id: "blue",
				intent: "Hold the flight over the convoy.",
				argument: "The givens give four hours of station time.",
				action: "The flight launches early.",
			})
			.await
			.expect("a move");
		let red_move = store
			.add_move(&NewMove {
				game_id,
				turn: 1,
				side_id: "red",
				intent: "Find the convoy at first light.",
				argument: "The coastal sensors find within forty minutes.",
				action: "The watchers sweep the northern strait.",
			})
			.await
			.expect("a move");

		// A move takes one ruling, and a second attempt at it does not overwrite the first.
		assert!(
			store
				.rule_move(blue_move, RulingWord::Ok, "stands on the givens")
				.await
				.expect("ruled")
		);
		assert!(
			!store
				.rule_move(blue_move, RulingWord::Fail, "a late second word")
				.await
				.expect("kept")
		);
		assert!(
			store
				.rule_move(red_move, RulingWord::Part, "half the watchers")
				.await
				.expect("ruled")
		);

		let moves = store.game_moves(game_id).await.expect("read");
		assert_eq!(moves.len(), 2);
		assert_eq!(moves[0].outcome, "ok");
		assert_eq!(moves[0].ruling, "stands on the givens");
		assert_eq!(moves[1].outcome, "part");

		// The sides come back without their private briefs.
		let read_sides = store.game_sides(game_id).await.expect("read");
		assert_eq!(read_sides.len(), 2);
		assert_eq!(read_sides[0].label, "blue");
		assert_eq!(read_sides[0].name, "Bluefleet");

		// The game closes, and is found by number and by slug.
		store
			.finish_game(game_id, "played out", 0.83)
			.await
			.expect("finished");
		let row = store
			.game_by_id(game_id)
			.await
			.expect("read")
			.expect("there");
		assert_eq!(row.stop_reason, "played out");
		assert!((row.cost_usd - 0.83).abs() < 1e-9);
		let by_slug = store
			.latest_game_by_slug("strait")
			.await
			.expect("read")
			.expect("there");
		assert_eq!(by_slug.id, game_id);
		assert!(
			store
				.latest_game_by_slug("nowhere")
				.await
				.expect("read")
				.is_none()
		);
		assert_eq!(store.recent_games(10).await.expect("read").len(), 1);
	}

	#[sqlx::test]
	async fn the_analysis_and_the_indicators_that_can_be_queried_are_kept(pool: SqlitePool) {
		let store = store(pool);
		let game_id = store
			.start_game(
				&NewGame {
					slug: "grid",
					title: "The Northglen utility",
					situation: "A tabletop.",
					turns: 2,
					max_cost_usd: 1.0,
				},
				&sides(),
			)
			.await
			.expect("started");
		let analysis = Analysis {
			decision_points: vec!["Where the flight went first.".into()],
			broken_assumptions: vec![BrokenAssumption {
				side_id: "blue".into(),
				assumption: "the flight could be two places.".into(),
			}],
			indicators: vec![
				Indicator {
					text: "the flight's hours".into(),
					side_id: "blue".into(),
					query: "patrol aircraft hours".into(),
				},
				Indicator {
					text: "an observation without a query".into(),
					side_id: "red".into(),
					query: String::new(),
				},
			],
		};
		store
			.store_analysis(game_id, &analysis)
			.await
			.expect("stored");
		let row = store
			.game_by_id(game_id)
			.await
			.expect("read")
			.expect("there");
		assert!(row.analysis.contains("Decision points"), "{}", row.analysis);
		assert!(row.analysis.contains("**blue**"), "{}", row.analysis);
		let for_watch = store.indicators_for_watch(game_id).await.expect("read");
		assert_eq!(for_watch.len(), 1, "only the indicator that can be queried");
		assert_eq!(for_watch[0].query, "patrol aircraft hours");
		assert_eq!(for_watch[0].side_id, "blue");
	}
}
