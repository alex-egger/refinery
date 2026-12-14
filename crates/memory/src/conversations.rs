//! The conversations: what each tab sent and what came back, kept so that a later run can take
//! one up again with `/resume`.

use super::{Store, now};

/// A conversation as `/resume` lists it, without its history.
pub struct Listed {
	pub id: i64,
	pub title: String,
	pub mode: String,
	pub turns: i64,
	pub tokens: i64,
	pub cost_usd: f64,
	pub updated_at: String,
}

/// A conversation with its history, as `/resume` reads it back.
pub struct Conversation {
	pub id: i64,
	pub revision: i64,
	pub title: String,
	pub mode: String,
	pub turns: i64,
	pub tokens: i64,
	pub cost_usd: f64,
	pub created_at: String,
	pub updated_at: String,
	/// The history as JSON.
	pub messages: String,
}

/// A tab's conversation as it is written: the whole history, every time.
pub struct Written<'a> {
	/// One more than the last write of the same conversation.
	pub revision: i64,
	pub title: &'a str,
	/// `build`, `design`, or empty.
	pub mode: &'a str,
	/// The prompts the user sent.
	pub turns: i64,
	pub tokens: i64,
	pub cost_usd: f64,
	/// The history as JSON.
	pub messages: &'a str,
}

impl Store {
	/// Write a conversation. With no `id` it is a new one, and its id is given back. With one, the
	/// row is brought up to date; `None` says there is no such conversation here any more, or
	/// that what is there is newer.
	pub fn keep_conversation<'a>(
		&'a self,
		id: Option<i64>,
		written: Written<'a>,
	) -> refinery_base::BoxedFuture<'a, sqlx::Result<Option<i64>>> {
		std::boxed::Box::pin(self.keep_conversation_chain(id, written))
	}

	async fn keep_conversation_chain(
		&self,
		id: Option<i64>,
		written: Written<'_>,
	) -> sqlx::Result<Option<i64>> {
		match id {
			None => {
				let saved = sqlx::query!(
					r#"
					INSERT INTO conversations
						(workspace, title, revision, mode, turns, tokens, cost_usd, messages,
						 created_at, updated_at)
					VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9)
					RETURNING id
					"#,
					self.workspace,
					written.title,
					written.revision,
					written.mode,
					written.turns,
					written.tokens,
					written.cost_usd,
					written.messages,
					now()
				)
				.fetch_one(&self.pool)
				.await?;
				Ok(Some(saved.id))
			}
			Some(id) => {
				let changed = sqlx::query!(
					r#"
					UPDATE conversations
					SET title = ?3, revision = ?4, mode = ?5, turns = ?6, tokens = ?7,
					    cost_usd = ?8, messages = ?9, updated_at = ?10
					WHERE id = ?1 AND workspace = ?2 AND revision < ?4
					"#,
					id,
					self.workspace,
					written.title,
					written.revision,
					written.mode,
					written.turns,
					written.tokens,
					written.cost_usd,
					written.messages,
					now()
				)
				.execute(&self.pool)
				.await?
				.rows_affected();
				Ok((changed == 1).then_some(id))
			}
		}
	}

	/// The conversations saved or written most lately, newest first.
	pub fn conversations<'a>(
		&'a self,
		limit: usize,
	) -> refinery_base::BoxedFuture<'a, sqlx::Result<Vec<Listed>>> {
		std::boxed::Box::pin(self.conversations_chain(limit))
	}

	async fn conversations_chain(&self, limit: usize) -> sqlx::Result<Vec<Listed>> {
		sqlx::query_as!(
			Listed,
			r#"
			SELECT id, title, mode, turns, tokens, cost_usd, updated_at
			FROM conversations
			WHERE workspace = ?1
			ORDER BY updated_at DESC, id DESC
			LIMIT ?2
			"#,
			self.workspace,
			limit as i64
		)
		.fetch_all(&self.pool)
		.await
	}

	/// One conversation with its history. `None` when there is none with that `id` here.
	pub fn conversation<'a>(
		&'a self,
		id: i64,
	) -> refinery_base::BoxedFuture<'a, sqlx::Result<Option<Conversation>>> {
		std::boxed::Box::pin(self.conversation_chain(id))
	}

	async fn conversation_chain(&self, id: i64) -> sqlx::Result<Option<Conversation>> {
		sqlx::query_as!(
			Conversation,
			r#"
			SELECT id, revision, title, mode, turns, tokens, cost_usd, created_at, updated_at,
			       messages
			FROM conversations
			WHERE id = ?1 AND workspace = ?2
			"#,
			id,
			self.workspace
		)
		.fetch_optional(&self.pool)
		.await
	}

	/// Remove a conversation. `false` when there is none with that `id` here.
	pub fn forget_conversation<'a>(
		&'a self,
		id: i64,
	) -> refinery_base::BoxedFuture<'a, sqlx::Result<bool>> {
		std::boxed::Box::pin(self.forget_conversation_chain(id))
	}

	async fn forget_conversation_chain(&self, id: i64) -> sqlx::Result<bool> {
		let removed = sqlx::query!(
			r#"DELETE FROM conversations WHERE id = ?1 AND workspace = ?2"#,
			id,
			self.workspace
		)
		.execute(&self.pool)
		.await?
		.rows_affected();
		Ok(removed == 1)
	}

	/// Remove every conversation but the newest `keep`. Answers how many were removed.
	pub fn trim_conversations<'a>(
		&'a self,
		keep: usize,
	) -> refinery_base::BoxedFuture<'a, sqlx::Result<u64>> {
		std::boxed::Box::pin(self.trim_conversations_chain(keep))
	}

	async fn trim_conversations_chain(&self, keep: usize) -> sqlx::Result<u64> {
		Ok(sqlx::query!(
			r#"
			DELETE FROM conversations
			WHERE workspace = ?1 AND id NOT IN (
				SELECT id FROM conversations
				WHERE workspace = ?1
				ORDER BY updated_at DESC, id DESC
				LIMIT ?2
			)
			"#,
			self.workspace,
			keep as i64
		)
		.execute(&self.pool)
		.await?
		.rows_affected())
	}
}

#[cfg(test)]
mod tests;
