//! A decision read whole: its options in order, its criteria, its scores, its register and
//! its points, so that `show` and the report draw the same thing.

use super::{Criterion, Decision, KeptScore, Point, Risk, Store};

impl Store {
	/// The decision with that number, whole. `None` when no decision of that number is here.
	pub fn decide_decision<'a>(
		&'a self,
		id: i64,
	) -> refinery_base::BoxedFuture<'a, sqlx::Result<Option<Decision>>> {
		std::boxed::Box::pin(self.decide_decision_chain(id))
	}

	async fn decide_decision_chain(&self, id: i64) -> sqlx::Result<Option<Decision>> {
		let Some(head) = sqlx::query!(
			r#"SELECT id, slug, question, opened_at FROM decisions WHERE id = ?1"#,
			id
		)
		.fetch_optional(&self.pool)
		.await?
		else {
			return Ok(None);
		};
		let options = sqlx::query!(
			r#"SELECT name FROM decision_options WHERE decision_id = ?1 ORDER BY number"#,
			id
		)
		.fetch_all(&self.pool)
		.await?;
		let criteria = sqlx::query!(
			r#"
            SELECT name, weight AS "weight: f64"
            FROM decision_criteria
            WHERE decision_id = ?1
            ORDER BY id
            "#,
			id
		)
		.fetch_all(&self.pool)
		.await?;
		let scores = sqlx::query!(
			r#"
            SELECT option_name, criterion, score AS "score: i64", reason
            FROM decision_scores
            WHERE decision_id = ?1
            ORDER BY id
            "#,
			id
		)
		.fetch_all(&self.pool)
		.await?;
		let risks = sqlx::query!(
			r#"
            SELECT text, likelihood, impact, mitigation
            FROM decision_risks
            WHERE decision_id = ?1
            ORDER BY id
            "#,
			id
		)
		.fetch_all(&self.pool)
		.await?;
		let points = sqlx::query!(
			r#"
            SELECT trigger_text, options, watch
            FROM decision_points
            WHERE decision_id = ?1
            ORDER BY id
            "#,
			id
		)
		.fetch_all(&self.pool)
		.await?;
		Ok(Some(Decision {
			id: head.id,
			slug: head.slug,
			question: head.question,
			opened_at: head.opened_at,
			options: options.into_iter().map(|row| row.name).collect(),
			criteria: criteria
				.into_iter()
				.map(|row| Criterion {
					name: row.name,
					weight: row.weight,
				})
				.collect(),
			scores: scores
				.into_iter()
				.map(|row| KeptScore {
					option: row.option_name,
					criterion: row.criterion,
					score: row.score,
					reason: row.reason,
				})
				.collect(),
			risks: risks
				.into_iter()
				.map(|row| Risk {
					text: row.text,
					likelihood: row.likelihood,
					impact: row.impact,
					mitigation: row.mitigation,
				})
				.collect(),
			points: points
				.into_iter()
				.map(|row| Point {
					trigger: row.trigger_text,
					options: row
						.options
						.lines()
						.map(str::to_string)
						.filter(|line| !line.is_empty())
						.collect(),
					watch: row.watch,
				})
				.collect(),
		}))
	}
}
