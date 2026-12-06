//! The decisions, in the file: a question and its options, the criteria and their weights,
//! a score per option and criterion with the reason it was given, the register of risks, and
//! the decision points that would reopen it.
//!
//! A score is an argument written down with its reason, not a measurement, and nothing here
//! decides. A pair nobody scored is absent, never a zero: the totals name what is missing.
//!
//! One concern a file: opening under [`open`], the weighing under [`weigh`], the register and
//! the points under [`register`], the whole read under [`read`], the tests beside them.

mod open;
mod read;
mod register;
#[cfg(test)]
mod tests;
mod weigh;

use super::Store;

/// A decision as it is kept: its question, its options, its criteria, its scores, its risks
/// and its points.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Decision {
	pub id: i64,
	pub slug: String,
	pub question: String,
	pub opened_at: String,
	/// The options, in the order `open` was given them.
	pub options: Vec<String>,
	pub criteria: Vec<Criterion>,
	pub scores: Vec<KeptScore>,
	pub risks: Vec<Risk>,
	pub points: Vec<Point>,
}

/// One criterion, and the weight it was given. A weight is positive; the share of the whole
/// the criterion holds is its weight over their sum.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Criterion {
	pub name: String,
	pub weight: f64,
}

/// One score, named by the pair it sits in and carried with the reason it was given.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct KeptScore {
	pub option: String,
	pub criterion: String,
	/// 1 barely counts for the option on this criterion, 5 counts fully.
	pub score: i64,
	pub reason: String,
}

/// One line of the register.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Risk {
	pub text: String,
	pub likelihood: String,
	pub impact: String,
	pub mitigation: String,
}

/// What would reopen the decision, and the options it would then hold. `watch` names the
/// watch the point became, when a query can be run for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Point {
	pub trigger: String,
	/// One line an option.
	pub options: Vec<String>,
	pub watch: String,
}

impl Store {
	/// The number of the decision opened last, when there is one.
	pub(crate) async fn decide_latest(&self) -> sqlx::Result<Option<i64>> {
		sqlx::query_scalar!(
			r#"SELECT id AS "id: i64" FROM decisions ORDER BY id DESC LIMIT 1"#
		)
		.fetch_optional(&self.pool)
		.await
	}

	/// The decision that asks that exact question, when one is here: a question already kept
	/// is not opened twice.
	pub(crate) async fn decision_by_question(
		&self,
		question: &str,
	) -> sqlx::Result<Option<Decision>> {
		let Some(id) = sqlx::query_scalar!(
			r#"SELECT id AS "id: i64" FROM decisions WHERE question = ?1"#,
			question
		)
		.fetch_optional(&self.pool)
		.await?
		else {
			return Ok(None);
		};
		self.decide_decision(id).await
	}

	/// Whether a slug is taken already, so the next one made from a question can be told
	/// apart from it.
	pub(crate) async fn decision_slug_taken(&self, slug: &str) -> sqlx::Result<bool> {
		sqlx::query_scalar!(
			r#"SELECT count(*) AS "taken: i64" FROM decisions WHERE slug = ?1"#,
			slug
		)
		.fetch_one(&self.pool)
		.await
		.map(|taken| taken > 0)
	}
}

#[cfg(test)]
mod head_tests {
	use sqlx::SqlitePool;

	use super::*;

	fn app(pool: SqlitePool) -> Store {
		Store::on(pool, "/work/app")
	}

	#[sqlx::test]
	async fn an_unasked_question_is_nowhere_and_a_slug_is_taken_once(pool: SqlitePool) {
		let store = app(pool);
		assert!(store.decide_latest().await.unwrap().is_none());
		assert!(
			store
				.decision_by_question("build or buy?")
				.await
				.unwrap()
				.is_none()
		);
		assert!(!store.decision_slug_taken("build-or-buy").await.unwrap());
		let id = store
			.decide_open(
				"build or buy?",
				"build-or-buy",
				&["build".into(), "buy".into()],
			)
			.await
			.unwrap();
		assert_eq!(store.decide_latest().await.unwrap(), Some(id));
		assert!(
			store
				.decision_by_question(" build or buy? ")
				.await
				.unwrap()
				.is_none(),
			"the question is matched as it was kept, not as it was trimmed"
		);
		assert!(store.decision_slug_taken("build-or-buy").await.unwrap());
	}
}
