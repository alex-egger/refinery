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
pub struct Analysis {
	pub decision_points: Vec<String>,
	pub broken_assumptions: Vec<BrokenAssumption>,
	pub indicators: Vec<Indicator>,
}

/// An assumption a side held that broke, with the side that held it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrokenAssumption {
	pub side_id: String,
	pub assumption: String,
}

/// An indicator for the next game: something observable that an assumption rested on. One that
/// can be given a query carries `query`, and becomes a watch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Indicator {
	pub text: String,
	pub side_id: String,
	pub query: String,
}

/// One move as it is stored, with its number and its ruling. The private note a side filed is
/// never read back here: it went to that side alone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredMove {
	pub id: i64,
	pub turn: i64,
	pub side_id: String,
	pub intent: String,
	pub argument: String,
	pub action: String,
	pub outcome: String,
	/// The referee's reason, empty until ruled.
	pub ruling: String,
}

/// One side as the log shows it. Its private brief is written once and never read back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredSide {
	pub side_id: String,
	pub name: String,
	pub objective: String,
	pub can: String,
	pub cannot: String,
	/// The name the ledger records this side's calls under.
	pub label: String,
	/// The model that answered this side, as the provider knows it: the one the scenario
	/// named for it, or the game's own. Empty for a game played before this was kept.
	pub model: String,
}

/// A played game, as `list` and `show` name it.
#[derive(Debug, Clone, PartialEq)]
pub struct GameRow {
	pub id: i64,
	pub slug: String,
	pub title: String,
	pub situation: String,
	pub turns: i64,
	pub max_cost_usd: f64,
	pub started_at: String,
	pub finished_at: String,
	pub stop_reason: String,
	pub cost_usd: f64,
	/// The model every leaf that names none of its own ran on — the white cell, the
	/// after-action, and a side whose scenario names no model — as the provider knows it.
	/// Empty for a game played before this was kept.
	pub model: String,
	/// What the after-action leaf wrote, empty until it ran.
	pub analysis: String,
}

/// A word the referee rules with: `ok`, `part` or `fail`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RulingWord {
	Ok,
	Part,
	Fail,
}

impl RulingWord {
	/// The word a ruling line takes, and the only ones.
	pub fn parse(word: &str) -> Option<Self> {
		match word.trim().to_ascii_lowercase().as_str() {
			"ok" => Some(Self::Ok),
			"part" => Some(Self::Part),
			"fail" => Some(Self::Fail),
			_ => None,
		}
	}

	pub fn name(self) -> &'static str {
		match self {
			Self::Ok => "ok",
			Self::Part => "part",
			Self::Fail => "fail",
		}
	}
}

/// The arguments of a new game's row.
pub struct NewGame<'a> {
	pub slug: &'a str,
	pub title: &'a str,
	pub situation: &'a str,
	pub turns: usize,
	pub max_cost_usd: f64,
	/// The model every leaf that names none of its own runs on.
	pub model: &'a str,
}

/// One side to write when a game opens.
pub struct NewSide<'a> {
	pub side_id: &'a str,
	pub name: &'a str,
	pub objective: &'a str,
	pub can: &'a str,
	pub cannot: &'a str,
	pub private_brief: &'a str,
	pub model: &'a str,
	pub label: &'a str,
}

/// The arguments of a new move's row.
pub struct NewMove<'a> {
	pub game_id: i64,
	pub turn: usize,
	pub side_id: &'a str,
	pub intent: &'a str,
	pub argument: &'a str,
	pub action: &'a str,
}

impl Store {
	/// Open a game: its row and one row per side. The game's number comes back.
	pub fn start_game<'a>(
		&'a self,
		game: &'a NewGame<'a>,
		sides: &'a [NewSide<'a>],
	) -> refinery_base::BoxedFuture<'a, sqlx::Result<i64>> {
		std::boxed::Box::pin(self.start_game_chain(game, sides))
	}

	async fn start_game_chain(
		&self,
		game: &NewGame<'_>,
		sides: &[NewSide<'_>],
	) -> sqlx::Result<i64> {
		let mut tx = self.pool.begin().await?;
		let kept = sqlx::query!(
			r#"INSERT INTO games (slug, title, situation, turns, max_cost_usd, model, started_at)
			   VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
			   RETURNING id AS "id!""#,
			game.slug,
			game.title,
			game.situation,
			game.turns as i64,
			game.max_cost_usd,
			game.model,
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
	pub fn start_turn<'a>(
		&'a self,
		game_id: i64,
		turn: usize,
	) -> refinery_base::BoxedFuture<'a, sqlx::Result<()>> {
		std::boxed::Box::pin(self.start_turn_chain(game_id, turn))
	}

	async fn start_turn_chain(&self, game_id: i64, turn: usize) -> sqlx::Result<()> {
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
	pub fn add_move<'a>(
		&'a self,
		play: &'a NewMove<'a>,
	) -> refinery_base::BoxedFuture<'a, sqlx::Result<i64>> {
		std::boxed::Box::pin(self.add_move_chain(play))
	}

	async fn add_move_chain(&self, play: &NewMove<'_>) -> sqlx::Result<i64> {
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
	pub fn rule_move<'a>(
		&'a self,
		move_id: i64,
		word: RulingWord,
		reason: &'a str,
	) -> refinery_base::BoxedFuture<'a, sqlx::Result<bool>> {
		std::boxed::Box::pin(self.rule_move_chain(move_id, word, reason))
	}

	async fn rule_move_chain(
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
	pub fn finish_game<'a>(
		&'a self,
		game_id: i64,
		stop_reason: &'a str,
		cost_usd: f64,
	) -> refinery_base::BoxedFuture<'a, sqlx::Result<()>> {
		std::boxed::Box::pin(self.finish_game_chain(game_id, stop_reason, cost_usd))
	}

	async fn finish_game_chain(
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
	pub fn game_moves<'a>(
		&'a self,
		game_id: i64,
	) -> refinery_base::BoxedFuture<'a, sqlx::Result<Vec<StoredMove>>> {
		std::boxed::Box::pin(self.game_moves_chain(game_id))
	}

	async fn game_moves_chain(&self, game_id: i64) -> sqlx::Result<Vec<StoredMove>> {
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
	pub fn game_sides<'a>(
		&'a self,
		game_id: i64,
	) -> refinery_base::BoxedFuture<'a, sqlx::Result<Vec<StoredSide>>> {
		std::boxed::Box::pin(self.game_sides_chain(game_id))
	}

	async fn game_sides_chain(&self, game_id: i64) -> sqlx::Result<Vec<StoredSide>> {
		sqlx::query_as!(
			StoredSide,
			r#"SELECT side_id, name, objective, can, cannot, label, model
			   FROM game_sides WHERE game_id = ?1 ORDER BY id"#,
			game_id
		)
		.fetch_all(&self.pool)
		.await
	}

	/// The games of this workspace, latest first.
	pub fn recent_games<'a>(
		&'a self,
		limit: usize,
	) -> refinery_base::BoxedFuture<'a, sqlx::Result<Vec<GameRow>>> {
		std::boxed::Box::pin(self.recent_games_chain(limit))
	}

	async fn recent_games_chain(&self, limit: usize) -> sqlx::Result<Vec<GameRow>> {
		sqlx::query_as!(
			GameRow,
			r#"SELECT id, slug, title, situation, turns, max_cost_usd, started_at, finished_at,
			      stop_reason, cost_usd, model, analysis
			   FROM games ORDER BY id DESC LIMIT ?1"#,
			limit as i64
		)
		.fetch_all(&self.pool)
		.await
	}

	/// One game by its number.
	pub fn game_by_id<'a>(
		&'a self,
		game_id: i64,
	) -> refinery_base::BoxedFuture<'a, sqlx::Result<Option<GameRow>>> {
		std::boxed::Box::pin(self.game_by_id_chain(game_id))
	}

	async fn game_by_id_chain(&self, game_id: i64) -> sqlx::Result<Option<GameRow>> {
		sqlx::query_as!(
			GameRow,
			r#"SELECT id, slug, title, situation, turns, max_cost_usd, started_at, finished_at,
			      stop_reason, cost_usd, model, analysis
			   FROM games WHERE id = ?1"#,
			game_id
		)
		.fetch_optional(&self.pool)
		.await
	}

	/// The latest game played from `slug`.
	pub fn latest_game_by_slug<'a>(
		&'a self,
		slug: &'a str,
	) -> refinery_base::BoxedFuture<'a, sqlx::Result<Option<GameRow>>> {
		std::boxed::Box::pin(self.latest_game_by_slug_chain(slug))
	}

	async fn latest_game_by_slug_chain(&self, slug: &str) -> sqlx::Result<Option<GameRow>> {
		sqlx::query_as!(
			GameRow,
			r#"SELECT id, slug, title, situation, turns, max_cost_usd, started_at, finished_at,
			      stop_reason, cost_usd, model, analysis
			   FROM games WHERE slug = ?1 ORDER BY id DESC LIMIT 1"#,
			slug
		)
		.fetch_optional(&self.pool)
		.await
	}

	/// Store what the after-action leaf wrote, and its indicators.
	pub fn store_analysis<'a>(
		&'a self,
		game_id: i64,
		analysis: &'a Analysis,
	) -> refinery_base::BoxedFuture<'a, sqlx::Result<()>> {
		std::boxed::Box::pin(self.store_analysis_chain(game_id, analysis))
	}

	async fn store_analysis_chain(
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
	pub fn indicators_for_watch<'a>(
		&'a self,
		game_id: i64,
	) -> refinery_base::BoxedFuture<'a, sqlx::Result<Vec<Indicator>>> {
		std::boxed::Box::pin(self.indicators_for_watch_chain(game_id))
	}

	async fn indicators_for_watch_chain(&self, game_id: i64) -> sqlx::Result<Vec<Indicator>> {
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
mod tests;
