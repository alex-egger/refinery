//! The weighing: a criterion and its weight, and a score per option and criterion with the
//! reason it was given.

use super::Store;
use crate::loop_v1::memory::now;

impl Store {
	/// Keep a criterion with its weight. The weight is replaced when the criterion is named
	/// again, so that its share of the whole moves with it.
	pub(crate) async fn decide_criterion(
		&self,
		decision: i64,
		name: &str,
		weight: f64,
	) -> sqlx::Result<()> {
		sqlx::query!(
			r#"
            INSERT INTO decision_criteria (decision_id, name, weight) VALUES (?1, ?2, ?3)
            ON CONFLICT (decision_id, name) DO UPDATE SET weight = excluded.weight
            "#,
			decision,
			name,
			weight
		)
		.execute(&self.pool)
		.await?;
		Ok(())
	}

	/// Keep one score, with its reason. Scoring the same pair again replaces the score and
	/// the reason, and the answer says so. False when the pair is not the decision's, which
	/// the tool refuses by name before this is reached.
	pub(crate) async fn decide_score(
		&self,
		decision: i64,
		option: &str,
		criterion: &str,
		score: i64,
		reason: &str,
	) -> sqlx::Result<bool> {
		let written = sqlx::query!(
			r#"
            INSERT INTO decision_scores (decision_id, option_name, criterion, score, reason,
                                         scored_at)
            SELECT d.id, o.name, c.name, ?4, ?5, ?6
            FROM decisions d
            JOIN decision_options o ON o.decision_id = d.id AND o.name = ?2
            JOIN decision_criteria c ON c.decision_id = d.id AND c.name = ?3
            WHERE d.id = ?1
            ON CONFLICT (decision_id, option_name, criterion) DO UPDATE
            SET score = excluded.score, reason = excluded.reason, scored_at = excluded.scored_at
            RETURNING score
            "#,
			decision,
			option,
			criterion,
			score,
			reason,
			now()
		)
		.fetch_optional(&self.pool)
		.await?;
		Ok(written.is_some())
	}
}
