//! The analysis of competing hypotheses, in the file: a matrix over a question, its hypotheses as
//! the columns, its evidence as the rows — every row tied to the stored source it stands on — and
//! a rating in every cell. A rating is the analyst's judgement, written down so that it can be
//! argued with; nothing here calls a hypothesis true.

use super::{Store, now};

/// A matrix as it is kept: its question, its columns, its rows and its cells.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AchMatrix {
	pub id: i64,
	pub question: String,
	pub opened_at: String,
	pub hypotheses: Vec<AchHypothesis>,
	pub evidence: Vec<AchEvidence>,
	pub ratings: Vec<AchRating>,
}

impl AchMatrix {
	/// The matrix as the arithmetic sees it: one row of effective scores per evidence row, an
	/// unrated cell counted as 0 (neutral), one column per hypothesis, in order.
	pub fn cells(&self) -> Vec<Vec<i64>> {
		let cell = |row: i64, column: i64| {
			self.ratings
				.iter()
				.find(|rating| rating.evidence == row && rating.hypothesis == column)
				.map(|rating| rating.score)
				.unwrap_or(0)
		};
		self.evidence
			.iter()
			.map(|row| {
				self.hypotheses
					.iter()
					.map(|hypothesis| cell(row.number, hypothesis.number))
					.collect()
			})
			.collect()
	}

	/// Whether the evidence row `number` carries any rating at all.
	pub fn rated(&self, number: i64) -> bool {
		self.ratings.iter().any(|rating| rating.evidence == number)
	}

	/// How many cells were overridden by the analyst through `/ach rate`.
	pub fn overridden(&self) -> usize {
		self.ratings
			.iter()
			.filter(|rating| rating.by == "user")
			.count()
	}
}

/// One column of a matrix.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AchHypothesis {
	/// Its place, counted from 1 in the order the matrix was opened with.
	pub number: i64,
	pub text: String,
}

/// One row of a matrix, and the stored source it stands on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AchEvidence {
	/// Its place, counted from 1 in the order the rows were added.
	pub number: i64,
	pub text: String,
	/// The source's number, as a report cites it: `[S12]`.
	pub source_id: i64,
	/// The source's title, when the source is still kept. A source can leave the file when the
	/// cap makes room; the analysis outlives its snapshot.
	pub source_title: Option<String>,
}

/// One cell's rating, named by the row and the column it sits in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AchRating {
	pub evidence: i64,
	pub hypothesis: i64,
	/// 2 very inconsistent, 1 inconsistent, 0 neutral, -1 consistent, -2 very consistent.
	pub score: i64,
	pub note: String,
	/// Who set it: `model` for the tool, `user` for `/ach rate`, which overrides.
	pub by: String,
}

impl Store {
	/// Keep a matrix and its hypotheses, and return its number.
	pub fn ach_open<'a>(
		&'a self,
		question: &'a str,
		hypotheses: &'a [String],
	) -> refinery_base::BoxedFuture<'a, sqlx::Result<i64>> {
		std::boxed::Box::pin(self.ach_open_chain(question, hypotheses))
	}

	async fn ach_open_chain(
		&self,
		question: &str,
		hypotheses: &[String],
	) -> sqlx::Result<i64> {
		let mut tx = self.pool.begin().await?;
		let kept = sqlx::query!(
			r#"INSERT INTO ach_matrices (question, opened_at) VALUES (?1, ?2) RETURNING id"#,
			question,
			now()
		)
		.fetch_one(&mut *tx)
		.await?;
		for (at, text) in hypotheses.iter().enumerate() {
			sqlx::query!(
				r#"INSERT INTO ach_hypotheses (matrix_id, number, text) VALUES (?1, ?2, ?3)"#,
				kept.id,
				at as i64 + 1,
				text
			)
			.execute(&mut *tx)
			.await?;
		}
		tx.commit().await?;
		Ok(kept.id)
	}

	/// Add an evidence row to a matrix, and return its number in the matrix.
	pub fn ach_add_evidence<'a>(
		&'a self,
		matrix: i64,
		text: &'a str,
		source_id: i64,
	) -> refinery_base::BoxedFuture<'a, sqlx::Result<i64>> {
		std::boxed::Box::pin(self.ach_add_evidence_chain(matrix, text, source_id))
	}

	async fn ach_add_evidence_chain(
		&self,
		matrix: i64,
		text: &str,
		source_id: i64,
	) -> sqlx::Result<i64> {
		let number = sqlx::query_scalar!(
			r#"SELECT coalesce(max(number), 0) AS "last: i64" FROM ach_evidence
               WHERE matrix_id = ?1"#,
			matrix
		)
		.fetch_one(&self.pool)
		.await?
			+ 1;
		sqlx::query!(
			r#"INSERT INTO ach_evidence (matrix_id, source_id, number, text, added_at)
               VALUES (?1, ?2, ?3, ?4, ?5)"#,
			matrix,
			source_id,
			number,
			text,
			now()
		)
		.execute(&self.pool)
		.await?;
		Ok(number)
	}

	/// Write a cell's rating, over the one there when there is one. False when the row and the
	/// column named are not in the matrix.
	pub fn ach_set_rating<'a>(
		&'a self,
		matrix: i64,
		evidence: i64,
		hypothesis: i64,
		score: i64,
		note: &'a str,
		by: &'a str,
	) -> refinery_base::BoxedFuture<'a, sqlx::Result<bool>> {
		std::boxed::Box::pin(
			self.ach_set_rating_chain(matrix, evidence, hypothesis, score, note, by),
		)
	}

	async fn ach_set_rating_chain(
		&self,
		matrix: i64,
		evidence: i64,
		hypothesis: i64,
		score: i64,
		note: &str,
		by: &str,
	) -> sqlx::Result<bool> {
		let written = sqlx::query!(
            r#"
            INSERT INTO ach_ratings (matrix_id, evidence_id, hypothesis_id, score, note, set_by,
                                     set_at)
            SELECT m.id, e.id, h.id, ?4, ?5, ?6, ?7
            FROM ach_matrices m
            JOIN ach_evidence e ON e.matrix_id = m.id AND e.number = ?2
            JOIN ach_hypotheses h ON h.matrix_id = m.id AND h.number = ?3
            WHERE m.id = ?1
            ON CONFLICT(matrix_id, evidence_id, hypothesis_id) DO UPDATE
            SET score = excluded.score, note = excluded.note, set_by = excluded.set_by,
                set_at = excluded.set_at
            RETURNING score
            "#,
            matrix,
            evidence,
            hypothesis,
            score,
            note,
            by,
            now()
        )
        .fetch_optional(&self.pool)
        .await?;
		Ok(written.is_some())
	}

	/// The matrix with that number, whole: its columns, its rows with their sources' titles, and
	/// its cells.
	pub fn ach_matrix<'a>(
		&'a self,
		id: i64,
	) -> refinery_base::BoxedFuture<'a, sqlx::Result<Option<AchMatrix>>> {
		std::boxed::Box::pin(self.ach_matrix_chain(id))
	}

	async fn ach_matrix_chain(&self, id: i64) -> sqlx::Result<Option<AchMatrix>> {
		let Some(head) = sqlx::query!(
			r#"SELECT id, question, opened_at FROM ach_matrices WHERE id = ?1"#,
			id
		)
		.fetch_optional(&self.pool)
		.await?
		else {
			return Ok(None);
		};
		let hypotheses = sqlx::query!(
			r#"SELECT number, text FROM ach_hypotheses WHERE matrix_id = ?1 ORDER BY number"#,
			id
		)
		.fetch_all(&self.pool)
		.await?;
		let evidence = sqlx::query!(
			r#"
            SELECT e.number, e.text, e.source_id AS "source_id: i64",
                   s.title AS "source_title: String"
            FROM ach_evidence e
            LEFT JOIN sources s ON s.id = e.source_id
            WHERE e.matrix_id = ?1
            ORDER BY e.number
            "#,
			id
		)
		.fetch_all(&self.pool)
		.await?;
		let ratings = sqlx::query!(
			r#"
            SELECT e.number AS "evidence: i64", h.number AS "hypothesis: i64",
                   r.score AS "score: i64", r.note, r.set_by AS "by: String"
            FROM ach_ratings r
            JOIN ach_evidence e ON e.id = r.evidence_id
            JOIN ach_hypotheses h ON h.id = r.hypothesis_id
            WHERE r.matrix_id = ?1
            ORDER BY e.number, h.number
            "#,
			id
		)
		.fetch_all(&self.pool)
		.await?;
		Ok(Some(AchMatrix {
			id: head.id,
			question: head.question,
			opened_at: head.opened_at,
			hypotheses: hypotheses
				.into_iter()
				.map(|column| AchHypothesis {
					number: column.number,
					text: column.text,
				})
				.collect(),
			evidence: evidence
				.into_iter()
				.map(|row| AchEvidence {
					number: row.number,
					text: row.text,
					source_id: row.source_id,
					source_title: row.source_title,
				})
				.collect(),
			ratings: ratings
				.into_iter()
				.map(|cell| AchRating {
					evidence: cell.evidence,
					hypothesis: cell.hypothesis,
					score: cell.score,
					note: cell.note,
					by: cell.by,
				})
				.collect(),
		}))
	}

	/// The number of the matrix opened last, when there is one.
	pub fn ach_latest<'a>(
		&'a self,
	) -> refinery_base::BoxedFuture<'a, sqlx::Result<Option<i64>>> {
		std::boxed::Box::pin(self.ach_latest_chain())
	}

	async fn ach_latest_chain(&self) -> sqlx::Result<Option<i64>> {
		sqlx::query_scalar!(
			r#"SELECT id AS "id: i64" FROM ach_matrices ORDER BY id DESC LIMIT 1"#
		)
		.fetch_optional(&self.pool)
		.await
	}
}

#[cfg(test)]
mod tests;
