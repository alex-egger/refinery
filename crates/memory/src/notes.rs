//! The notes: what `remember` saves and `recall` finds.

use super::{Kind, Note, Scope, Store, now};

/// What came of saving a note.
pub struct Saved {
	pub id: i64,
	/// The words were a note already, so that one was kept.
	pub existed: bool,
}

/// Notes by kind, for `stats`.
pub struct ByKind {
	pub kind: Kind,
	pub count: i64,
}

/// Words that match too many notes to be searched on.
const STOP_WORDS: &[&str] = &[
	"about", "all", "also", "am", "an", "and", "any", "are", "as", "at", "be", "because",
	"been", "but", "by", "can", "did", "do", "does", "for", "from", "get", "had", "has",
	"have", "he", "her", "his", "how", "if", "in", "into", "is", "it", "its", "just", "me",
	"my", "no", "not", "of", "on", "or", "our", "out", "she", "so", "some", "than", "that",
	"the", "their", "them", "then", "there", "these", "they", "this", "those", "to", "up",
	"us", "was", "we", "were", "what", "when", "where", "which", "who", "why", "will", "with",
	"would", "you", "your",
];

/// The most words one search is made of.
const MAX_TERMS: usize = 16;

impl Store {
	/// Put a note among those of `scope`. The same words in the same scope are one note.
	pub fn remember<'a>(
		&'a self,
		scope: Scope,
		kind: Kind,
		text: &'a str,
		origin: &'a str,
	) -> refinery_base::BoxedFuture<'a, sqlx::Result<Saved>> {
		std::boxed::Box::pin(self.remember_chain(scope, kind, text, origin))
	}

	async fn remember_chain(
		&self,
		scope: Scope,
		kind: Kind,
		text: &str,
		origin: &str,
	) -> sqlx::Result<Saved> {
		let workspace = self.workspace_of(scope);
		let saved = sqlx::query!(
			r#"
			INSERT INTO memories (scope, workspace, kind, text, origin, created_at, updated_at)
			VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)
			ON CONFLICT (scope, workspace, text) DO NOTHING
			RETURNING id
			"#,
			scope as Scope,
			workspace,
			kind as Kind,
			text,
			origin,
			now()
		)
		.fetch_optional(&self.pool)
		.await?;
		if let Some(saved) = saved {
			return Ok(Saved {
				id: saved.id,
				existed: false,
			});
		}
		let saved = sqlx::query!(
			r#"SELECT id FROM memories WHERE scope = ?1 AND workspace = ?2 AND text = ?3"#,
			scope as Scope,
			workspace,
			text
		)
		.fetch_one(&self.pool)
		.await?;
		Ok(Saved {
			id: saved.id,
			existed: true,
		})
	}

	/// Change a note in place. `false` when there is no note `id` here to change.
	pub(crate) async fn replace(
		&self,
		id: i64,
		kind: Kind,
		text: &str,
		origin: &str,
	) -> sqlx::Result<bool> {
		let changed = sqlx::query!(
			r#"
			UPDATE memories
			SET kind = ?2, text = ?3, origin = ?4, updated_at = ?5
			WHERE id = ?1 AND (scope = 'global' OR workspace = ?6)
			"#,
			id,
			kind as Kind,
			text,
			origin,
			now(),
			self.workspace
		)
		.execute(&self.pool)
		.await?
		.rows_affected();
		Ok(changed == 1)
	}

	/// Remove a note. `false` when there is no note `id` here to remove.
	pub fn forget<'a>(
		&'a self,
		id: i64,
	) -> refinery_base::BoxedFuture<'a, sqlx::Result<bool>> {
		std::boxed::Box::pin(self.forget_chain(id))
	}

	async fn forget_chain(&self, id: i64) -> sqlx::Result<bool> {
		let removed = sqlx::query!(
			r#"DELETE FROM memories WHERE id = ?1 AND (scope = 'global' OR workspace = ?2)"#,
			id,
			self.workspace
		)
		.execute(&self.pool)
		.await?
		.rows_affected();
		Ok(removed == 1)
	}

	/// The notes that match `query`, best first. Notes with every word of it come first; then
	/// notes with any two of them; a note with one word in common is not a match.
	pub fn search<'a>(
		&'a self,
		query: &'a str,
		kind: Option<Kind>,
		limit: usize,
	) -> refinery_base::BoxedFuture<'a, sqlx::Result<Vec<Note>>> {
		std::boxed::Box::pin(self.search_chain(query, kind, limit))
	}

	async fn search_chain(
		&self,
		query: &str,
		kind: Option<Kind>,
		limit: usize,
	) -> sqlx::Result<Vec<Note>> {
		let terms = terms(query);
		let mut notes = Vec::new();
		if let Some(all) = every_term(&terms) {
			notes = self.matching(&all, kind, limit).await?;
		}
		if notes.len() < limit
			&& let Some(pairs) = any_pair(&terms)
		{
			for note in self.matching(&pairs, kind, limit).await? {
				if notes.len() == limit {
					break;
				}
				if !notes.iter().any(|kept| kept.id == note.id) {
					notes.push(note);
				}
			}
		}
		for note in &notes {
			sqlx::query!(
				r#"UPDATE memories SET recalled = recalled + 1 WHERE id = ?1"#,
				note.id
			)
			.execute(&self.pool)
			.await?;
		}
		Ok(notes)
	}

	/// Notes that match an index pattern, best first.
	async fn matching(
		&self,
		pattern: &str,
		kind: Option<Kind>,
		limit: usize,
	) -> sqlx::Result<Vec<Note>> {
		sqlx::query_as!(
			Note,
			r#"
			SELECT m.id, m.scope AS "scope: Scope", m.kind AS "kind: Kind", m.text, m.origin,
			       m.updated_at, m.recalled
			FROM memories_fts
			JOIN memories m ON m.id = memories_fts.rowid
			WHERE memories_fts MATCH ?1
				AND (m.scope = 'global' OR m.workspace = ?2)
				AND (?3 IS NULL OR m.kind = ?3)
			ORDER BY bm25(memories_fts)
			LIMIT ?4
			"#,
			pattern,
			self.workspace,
			kind as Option<Kind>,
			limit as i64
		)
		.fetch_all(&self.pool)
		.await
	}

	/// The notes saved or changed most lately, newest first.
	pub fn recent<'a>(
		&'a self,
		limit: usize,
	) -> refinery_base::BoxedFuture<'a, sqlx::Result<Vec<Note>>> {
		std::boxed::Box::pin(self.recent_chain(limit))
	}

	async fn recent_chain(&self, limit: usize) -> sqlx::Result<Vec<Note>> {
		sqlx::query_as!(
			Note,
			r#"
			SELECT id, scope AS "scope: Scope", kind AS "kind: Kind", text, origin, updated_at, recalled
			FROM memories
			WHERE scope = 'global' OR workspace = ?1
			ORDER BY updated_at DESC, id DESC
			LIMIT ?2
			"#,
			self.workspace,
			limit as i64
		)
		.fetch_all(&self.pool)
		.await
	}

	/// How many notes there are of each kind.
	pub fn by_kind<'a>(&'a self) -> refinery_base::BoxedFuture<'a, sqlx::Result<Vec<ByKind>>> {
		std::boxed::Box::pin(self.by_kind_chain())
	}

	async fn by_kind_chain(&self) -> sqlx::Result<Vec<ByKind>> {
		Ok(sqlx::query!(
			r#"
			SELECT kind AS "kind: Kind", count(*) AS "count: i64"
			FROM memories
			WHERE scope = 'global' OR workspace = ?1
			GROUP BY kind
			ORDER BY kind
			"#,
			self.workspace
		)
		.fetch_all(&self.pool)
		.await?
		.into_iter()
		.map(|row| ByKind {
			kind: row.kind,
			count: row.count,
		})
		.collect())
	}
}

/// The words of a search that can tell notes apart: lowercased, each once, at most [`MAX_TERMS`].
pub(super) fn terms(query: &str) -> Vec<String> {
	let mut kept: Vec<String> = Vec::new();
	for word in query.split(|c: char| !c.is_alphanumeric() && c != '_' && c != '-') {
		if word.len() < 2 {
			continue;
		}
		let word = word.to_lowercase();
		if STOP_WORDS.contains(&word.as_str())
			|| kept.iter().any(|known: &String| known == &word)
		{
			continue;
		}
		if kept.len() == MAX_TERMS {
			break;
		}
		kept.push(word);
	}
	kept
}

/// A word as the index reads it: a phrase, so that nothing in it is taken for index syntax.
pub(super) fn phrase(term: &str) -> String {
	format!("\"{term}\"")
}

/// A search that needs every word.
fn every_term(terms: &[String]) -> Option<String> {
	(!terms.is_empty()).then(|| {
		terms
			.iter()
			.map(|term| phrase(term))
			.collect::<Vec<_>>()
			.join(" AND ")
	})
}

/// A search that needs any two words.
fn any_pair(terms: &[String]) -> Option<String> {
	(terms.len() >= 2).then(|| {
		(0..terms.len())
			.flat_map(|first| (first + 1..terms.len()).map(move |second| (first, second)))
			.map(|(first, second)| {
				format!("({} AND {})", phrase(&terms[first]), phrase(&terms[second]))
			})
			.collect::<Vec<_>>()
			.join(" OR ")
	})
}

#[cfg(test)]
mod tests;
