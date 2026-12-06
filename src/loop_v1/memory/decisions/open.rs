//! Opening a decision: the question, its slug and its options, kept together or not at all.

use super::Store;
use crate::loop_v1::memory::now;

impl Store {
	/// Keep a decision and the options it was opened with, and return its number. The slug is
	/// the caller's: it is checked for uniqueness with [`Store::decision_slug_taken`] before
	/// this is reached, so a clash here is a mistake surfaced as one.
	pub(crate) async fn decide_open(
		&self,
		question: &str,
		slug: &str,
		options: &[String],
	) -> sqlx::Result<i64> {
		let mut tx = self.pool.begin().await?;
		let kept = sqlx::query!(
			r#"INSERT INTO decisions (slug, question, opened_at) VALUES (?1, ?2, ?3) RETURNING id"#,
			slug,
			question,
			now()
		)
		.fetch_one(&mut *tx)
		.await?;
		for (at, name) in options.iter().enumerate() {
			sqlx::query!(
				r#"INSERT INTO decision_options (decision_id, number, name) VALUES (?1, ?2, ?3)"#,
				kept.id,
				at as i64 + 1,
				name
			)
			.execute(&mut *tx)
			.await?;
		}
		tx.commit().await?;
		Ok(kept.id)
	}
}
