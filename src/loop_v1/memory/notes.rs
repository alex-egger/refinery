//! The notes: what `remember` saves and `recall` finds.

use super::{Kind, Note, Scope, Store, now};

/// What came of saving a note.
pub(crate) struct Saved {
	pub id: i64,
	/// The words were a note already, so that one was kept.
	pub existed: bool,
}

/// Notes by kind, for `stats`.
pub(crate) struct ByKind {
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
	pub(crate) async fn remember(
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
	pub(crate) async fn forget(&self, id: i64) -> sqlx::Result<bool> {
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
	pub(crate) async fn search(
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
	pub(crate) async fn recent(&self, limit: usize) -> sqlx::Result<Vec<Note>> {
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
	pub(crate) async fn by_kind(&self) -> sqlx::Result<Vec<ByKind>> {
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
mod tests {
	use sqlx::SqlitePool;

	use super::*;

	fn app(pool: SqlitePool) -> Store {
		Store::on(pool, "/work/app")
	}

	#[sqlx::test]
	async fn a_note_is_saved_once_and_found_by_one_word(pool: SqlitePool) {
		let store = app(pool);
		let first = store
			.remember(
				Scope::Workspace,
				Kind::Decision,
				"the ledger lives in one SQLite file",
				"the user said",
			)
			.await
			.unwrap();
		let again = store
			.remember(
				Scope::Workspace,
				Kind::Fact,
				"the ledger lives in one SQLite file",
				"somewhere else",
			)
			.await
			.unwrap();
		assert_eq!(first.id, again.id);
		assert!(!first.existed && again.existed);

		let found = store.search("sqlite", None, 5).await.unwrap();
		assert_eq!(found.len(), 1);
		assert_eq!(found[0].id, first.id);
		assert_eq!(
			found[0].kind,
			Kind::Decision,
			"the first save is the one kept"
		);
		assert_eq!(found[0].recalled, 0);
		assert_eq!(
			found[0].line(),
			format!(
				"#{} [decision · workspace] the ledger lives in one SQLite file (the user said, {})",
				first.id,
				&found[0].updated_at[..10]
			)
		);
		// Searching for it counts as a recall.
		let found = store.search("ledgers live", None, 5).await.unwrap();
		assert_eq!(found[0].recalled, 1, "a word's other forms match too");
		assert!(store.search("postgres", None, 5).await.unwrap().is_empty());
	}

	#[sqlx::test]
	async fn every_word_first_then_any_two_and_never_one(pool: SqlitePool) {
		let store = app(pool);
		let test = store
			.remember(
				Scope::Workspace,
				Kind::HowTo,
				"run cargo test before every commit",
				"docs",
			)
			.await
			.unwrap();
		let message = store
			.remember(
				Scope::Workspace,
				Kind::HowTo,
				"the commit message says why",
				"docs",
			)
			.await
			.unwrap();
		store
			.remember(
				Scope::Workspace,
				Kind::Fact,
				"deploys happen on friday",
				"the user said",
			)
			.await
			.unwrap();

		// One note has all three words.
		let found = store.search("cargo test commit", None, 5).await.unwrap();
		assert_eq!(
			found.len(),
			1,
			"{:?}",
			found.iter().map(|n| n.text.as_str()).collect::<Vec<_>>()
		);
		assert_eq!(found[0].id, test.id);

		// A note with one word in common is not a match; with two, it is, after the better ones.
		let found = store.search("test commit message", None, 5).await.unwrap();
		let ids: Vec<i64> = found.iter().map(|note| note.id).collect();
		assert!(
			ids.contains(&test.id) && ids.contains(&message.id),
			"{ids:?}"
		);
		assert!(
			store
				.search("commit friday", None, 5)
				.await
				.unwrap()
				.is_empty()
		);

		// The words that match everything are not searched on.
		assert_eq!(
			terms("the commit is for every release"),
			["commit", "every", "release"]
		);
		assert!(
			store
				.search("the and of it", None, 5)
				.await
				.unwrap()
				.is_empty()
		);
	}

	#[sqlx::test]
	async fn a_workspace_note_stays_home_and_a_global_one_travels(pool: SqlitePool) {
		let app = app(pool.clone());
		let home = app
			.remember(
				Scope::Workspace,
				Kind::Preference,
				"short commits",
				"the user said",
			)
			.await
			.unwrap();
		let away = app
			.remember(
				Scope::Global,
				Kind::Preference,
				"answers end with a summary",
				"the user said",
			)
			.await
			.unwrap();
		let other = Store::on(pool, "/work/other");

		let found = other.search("commits", None, 5).await.unwrap();
		assert!(found.is_empty(), "another workspace does not see it");
		let found = other.search("summary", None, 5).await.unwrap();
		assert_eq!(found[0].id, away.id);
		assert_eq!(found[0].scope, Scope::Global);

		// A note of another workspace cannot be changed or removed by its number.
		assert!(
			!other
				.replace(home.id, Kind::Fact, "long commits", "nobody")
				.await
				.unwrap()
		);
		assert!(!other.forget(home.id).await.unwrap());
		assert!(app.forget(home.id).await.unwrap());
		assert!(!app.forget(home.id).await.unwrap());
	}

	#[sqlx::test]
	async fn a_kind_narrows_a_search_and_a_change_is_in_place(pool: SqlitePool) {
		let store = app(pool);
		let fact = store
			.remember(
				Scope::Workspace,
				Kind::Fact,
				"the cache is redis on port 6379",
				"redis.conf",
			)
			.await
			.unwrap();
		let how = store
			.remember(
				Scope::Workspace,
				Kind::HowTo,
				"flush the redis cache at off hours",
				"runbook",
			)
			.await
			.unwrap();
		let kinds: Vec<Kind> = store
			.search("redis", None, 5)
			.await
			.unwrap()
			.iter()
			.map(|note| note.kind)
			.collect();
		assert_eq!(kinds.len(), 2);
		let found = store.search("redis", Some(Kind::Fact), 5).await.unwrap();
		assert_eq!(
			found.iter().map(|note| note.id).collect::<Vec<_>>(),
			[fact.id]
		);

		assert!(
			store
				.replace(
					how.id,
					Kind::Decision,
					"the redis cache is flushed nightly by a cron job",
					"decided in standup"
				)
				.await
				.unwrap()
		);
		assert!(
			!store
				.replace(9_999, Kind::Fact, "nobody", "nowhere")
				.await
				.unwrap()
		);
		let found = store
			.search("cron nightly", Some(Kind::Decision), 5)
			.await
			.unwrap();
		assert_eq!(found.len(), 1);
		assert_eq!(found[0].id, how.id, "a changed note keeps its number");
		assert!(found[0].text.starts_with("the redis cache"));
		assert!(
			store.search("off hours", None, 5).await.unwrap().is_empty(),
			"the old words are gone"
		);
	}

	#[sqlx::test]
	async fn the_recent_list_and_the_counts(pool: SqlitePool) {
		let store = app(pool);
		assert!(store.recent(10).await.unwrap().is_empty());
		assert!(store.by_kind().await.unwrap().is_empty());
		for (kind, text) in [
			(Kind::Fact, "first note"),
			(Kind::Preference, "second note"),
			(Kind::Fact, "third note"),
		] {
			store
				.remember(Scope::Global, kind, text, "test")
				.await
				.unwrap();
		}
		let recent = store.recent(2).await.unwrap();
		assert_eq!(
			recent
				.iter()
				.map(|note| note.text.as_str())
				.collect::<Vec<_>>(),
			["third note", "second note"],
			"newest first, and the last saved of one second is the newest"
		);
		let counts = store.by_kind().await.unwrap();
		assert_eq!(
			counts.iter().map(|c| (c.kind, c.count)).collect::<Vec<_>>(),
			[(Kind::Fact, 2), (Kind::Preference, 1)]
		);
	}

	#[test]
	fn nothing_in_a_query_can_be_read_as_index_syntax() {
		for query in ["\" OR 1=1; --", "NEAR(a b)", "*", "cargo*", "(a NOT b) ^ c"] {
			let pattern = every_term(&terms(query)).unwrap_or_default();
			assert!(
				pattern
					.chars()
					.all(|c| c.is_alphanumeric() || " \"_-ANDOR".contains(c)),
				"{query:?} -> {pattern}"
			);
		}
		assert_eq!(
			every_term(&terms("RUN Cargo_Test run")),
			Some("\"run\" AND \"cargo_test\"".to_string()),
			"a word is lowercased and kept once"
		);
		assert_eq!(
			any_pair(&terms("one two three")),
			Some(
				"(\"one\" AND \"two\") OR (\"one\" AND \"three\") OR (\"two\" AND \"three\")"
					.to_string()
			)
		);
		assert!(every_term(&terms("!!!")).is_none());
		let many: Vec<String> = (1..=40).map(|n| format!("w{n}")).collect();
		assert_eq!(terms(&many.join(" ")).len(), MAX_TERMS);
	}

	#[tokio::test]
	async fn the_file_is_made_where_it_is_missing() {
		let dir = std::env::temp_dir().join(format!("refinery-memory-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&dir);
		let store = Store::open(&dir.join("deep").join("memory.db"), "/work/app")
			.await
			.expect("made");
		let saved = store
			.remember(Scope::Workspace, Kind::Fact, "made from nothing", "test")
			.await
			.unwrap();
		assert_eq!(
			store.search("nothing", None, 5).await.unwrap()[0].id,
			saved.id
		);
		// Opening it again finds the tables in place.
		let again = Store::open(&dir.join("deep").join("memory.db"), "/work/app")
			.await
			.expect("reopened");
		assert_eq!(
			again.search("nothing", None, 5).await.unwrap()[0].id,
			saved.id
		);
		drop((store, again));
		let _ = std::fs::remove_dir_all(&dir);
	}
}
