//! The sources: what a tool fetched, kept as a dated snapshot with a number, its text in units
//! that a search can point into and a report can cite.

use std::time::Duration;

use super::{
	Store, date_of,
	notes::{phrase, terms},
	now, stamp_before,
};

/// The most the units of every source take up together. Past it the oldest source goes first.
const CAP_BYTES: i64 = 256 * 1024 * 1024;
/// The most files the library holds. Past it, its own oldest file goes first.
const LIBRARY_FILES: i64 = 500;
/// The most units one pass of making room removes.
const REMOVED_AT_ONCE: usize = 2_000;
/// About how many characters a block of a page holds.
const BLOCK_CHARS: usize = 4_000;

/// Where a source came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, sqlx::Type)]
#[sqlx(rename_all = "snake_case")]
pub(crate) enum Origin {
	Web,
	Wayback,
	Feed,
	Library,
	Api,
}

impl Origin {
	pub(crate) fn name(self) -> &'static str {
		match self {
			Self::Web => "web",
			Self::Wayback => "wayback",
			Self::Feed => "feed",
			Self::Library => "library",
			Self::Api => "api",
		}
	}
}

/// One unit of a source as it is kept: a page, a block, a sheet or an item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Unit {
	pub label: String,
	pub text: String,
}

/// A source to keep, and its text in units.
pub(crate) struct NewSource<'a> {
	pub url: &'a str,
	pub final_url: &'a str,
	pub origin: Origin,
	/// What the source dates it, when it says.
	pub published_at: &'a str,
	/// Where a library file is in the workspace.
	pub path: &'a str,
	pub title: &'a str,
	pub content_type: &'a str,
	/// The SHA-256 of the bytes as they came.
	pub sha256: String,
	/// How the call that fetched it ended.
	pub status: u16,
	pub bytes: u64,
	pub units: Vec<Unit>,
}

/// One source, as the lists and the answers name it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Source {
	pub id: i64,
	pub url: String,
	pub final_url: String,
	pub origin: Origin,
	pub fetched_at: String,
	pub published_at: String,
	pub path: String,
	pub title: String,
	pub content_type: String,
	pub status: i64,
	pub bytes: i64,
	/// How many units it has.
	pub units: i64,
}

impl Source {
	/// `[S12] a title · https://… · web · fetched 2026-12-05`. The URL stands in for a missing
	/// title, and a long one is cut.
	pub(crate) fn line(&self) -> String {
		let title: String = self.title.chars().take(120).collect();
		let title = if title.is_empty() {
			self.url.as_str()
		} else {
			title.as_str()
		};
		format!(
			"[S{}] {title} · {} · {} · fetched {}",
			self.id,
			self.url,
			self.origin.name(),
			date_of(&self.fetched_at).unwrap_or(&self.fetched_at)
		)
	}
}

/// One unit as it is stored, with its number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Page {
	pub unit: i64,
	pub label: String,
	pub text: String,
}

/// A source with its units.
#[derive(Debug, Clone)]
pub(crate) struct Stored {
	pub source: Source,
	pub units: Vec<Page>,
}

impl Stored {
	/// The whole of what was fetched, its units in order.
	pub(crate) fn whole(&self) -> String {
		self.units
			.iter()
			.map(|unit| unit.text.as_str())
			.collect::<Vec<_>>()
			.join("\n\n")
	}
}

/// What a search found: a source, and the unit of it that matched best.
#[derive(Debug, Clone)]
pub(crate) struct Hit {
	pub source: Source,
	pub unit: i64,
	pub label: String,
	pub excerpt: String,
}

/// Today, as `2026-12-06`, by the UTC date: the day a daily allowance is counted in.
fn today() -> String {
	super::now().get(..10).unwrap_or_default().to_string()
}

impl Store {
	/// Keep a source and its units, and return its number. One that came with no unit gets an
	/// empty one, so that every source can be pointed into.
	pub(crate) async fn put(&self, source: &NewSource<'_>) -> sqlx::Result<i64> {
		let mut tx = self.pool.begin().await?;
		let kept = sqlx::query!(
			r#"
			INSERT INTO sources (url, final_url, origin, fetched_at, published_at, path, title,
			                     content_type, status, sha256, bytes)
			VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
			RETURNING id
			"#,
			source.url,
			source.final_url,
			source.origin as Origin,
			now(),
			source.published_at,
			source.path,
			source.title,
			source.content_type,
			source.status as i64,
			source.sha256,
			source.bytes as i64
		)
		.fetch_one(&mut *tx)
		.await?;
		if source.units.is_empty() {
			sqlx::query!(
				r#"INSERT INTO pages (source_id, unit, label, text) VALUES (?1, 1, 'whole', '')"#,
				kept.id
			)
			.execute(&mut *tx)
			.await?;
		}
		for (unit, page) in source.units.iter().enumerate() {
			sqlx::query!(
				r#"INSERT INTO pages (source_id, unit, label, text) VALUES (?1, ?2, ?3, ?4)"#,
				kept.id,
				unit as i64 + 1,
				page.label,
				page.text
			)
			.execute(&mut *tx)
			.await?;
		}
		tx.commit().await?;
		// The source is kept whether or not room was made now; the next one tries again.
		let _ = self.make_room().await;
		Ok(kept.id)
	}

	/// The copy of `url` fetched within `within`, with its units.
	pub(crate) async fn latest(
		&self,
		url: &str,
		within: Duration,
	) -> sqlx::Result<Option<Stored>> {
		self.stored(
			sqlx::query_as!(
				Source,
				r#"
				SELECT id, url, final_url, origin AS "origin: Origin", fetched_at, published_at,
				       path, title, content_type, status, bytes,
				       (SELECT count(*) FROM pages p WHERE p.source_id = sources.id) AS "units: i64"
				FROM sources
				WHERE url = ?1 AND fetched_at >= ?2
				ORDER BY fetched_at DESC, id DESC
				LIMIT 1
				"#,
				url,
				stamp_before(within.as_secs() as i64)
			)
			.fetch_optional(&self.pool)
			.await?,
		)
		.await
	}

	/// The source with that number, with its units.
	pub(crate) async fn by_id(&self, id: i64) -> sqlx::Result<Option<Stored>> {
		self.stored(
			sqlx::query_as!(
				Source,
				r#"
				SELECT id, url, final_url, origin AS "origin: Origin", fetched_at, published_at,
				       path, title, content_type, status, bytes,
				       (SELECT count(*) FROM pages p WHERE p.source_id = sources.id) AS "units: i64"
				FROM sources
				WHERE id = ?1
				"#,
				id
			)
			.fetch_optional(&self.pool)
			.await?,
		)
		.await
	}

	/// The sources fetched most lately, newest first.
	pub(crate) async fn recent_sources(&self, limit: usize) -> sqlx::Result<Vec<Source>> {
		sqlx::query_as!(
			Source,
			r#"
			SELECT id, url, final_url, origin AS "origin: Origin", fetched_at, published_at,
			       path, title, content_type, status, bytes,
			       (SELECT count(*) FROM pages p WHERE p.source_id = sources.id) AS "units: i64"
			FROM sources
			ORDER BY fetched_at DESC, id DESC
			LIMIT ?1
			"#,
			limit as i64
		)
		.fetch_all(&self.pool)
		.await
	}

	/// How many sources are stored.
	pub(crate) async fn count(&self) -> sqlx::Result<i64> {
		Ok(
			sqlx::query!(r#"SELECT count(*) AS "count: i64" FROM sources"#)
				.fetch_one(&self.pool)
				.await?
				.count,
		)
	}

	/// What a source with a daily allowance has spent today, by the UTC date.
	pub(crate) async fn spent(&self, source: &str) -> sqlx::Result<i64> {
		let today = today();
		Ok(sqlx::query!(
			r#"SELECT calls FROM api_calls WHERE day = ?1 AND source = ?2"#,
			today,
			source
		)
		.fetch_optional(&self.pool)
		.await?
		.map(|row| row.calls)
		.unwrap_or(0))
	}

	/// Count `calls` against a source's day.
	pub(crate) async fn spend(&self, source: &str, calls: i64) -> sqlx::Result<()> {
		let today = today();
		sqlx::query!(
			r#"INSERT INTO api_calls (day, source, calls) VALUES (?1, ?2, ?3)
			   ON CONFLICT(day, source) DO UPDATE SET calls = calls + excluded.calls"#,
			today,
			source,
			calls
		)
		.execute(&self.pool)
		.await?;
		Ok(())
	}

	/// The sources with a unit that matches `pattern`, the best first and once each, named by that
	/// unit. `within` keeps it to one source, `under` to the library files under a path, `of` to
	/// one origin.
	pub(crate) async fn find_sources(
		&self,
		pattern: &str,
		within: Option<i64>,
		under: Option<&str>,
		limit: usize,
		of: Option<Origin>,
	) -> sqlx::Result<Vec<Hit>> {
		if pattern.is_empty() {
			return Ok(Vec::new());
		}
		let under = under.map(|prefix| format!("{}%", escape_like(prefix)));
		let rows = sqlx::query!(
			r#"
			SELECT s.id, s.url, s.final_url, s.origin AS "origin: Origin", s.fetched_at,
			       s.published_at, s.path, s.title, s.content_type, s.status, s.bytes,
			       p.unit AS "unit: i64", p.label,
			       snippet(pages_fts, 1, '', '', '…', 24) AS "excerpt: String"
			FROM pages_fts
			JOIN pages p ON p.id = pages_fts.rowid
			JOIN sources s ON s.id = p.source_id
			WHERE pages_fts MATCH ?1
				AND (?2 IS NULL OR s.id = ?2)
				AND (?3 IS NULL OR s.path LIKE ?3 ESCAPE '\')
				AND (?5 IS NULL OR s.origin = ?5)
			ORDER BY bm25(pages_fts)
			LIMIT ?4
			"#,
			pattern,
			within,
			under,
			(limit * 8).min(400) as i64,
			of
		)
		.fetch_all(&self.pool)
		.await?;
		// The rows come best first: the first row of a source is its best unit.
		let mut hits: Vec<Hit> = Vec::new();
		for row in rows {
			if hits.iter().any(|hit| hit.source.id == row.id) {
				continue;
			}
			hits.push(Hit {
				source: Source {
					id: row.id,
					url: row.url,
					final_url: row.final_url,
					origin: row.origin,
					fetched_at: row.fetched_at,
					published_at: row.published_at,
					path: row.path,
					title: row.title,
					content_type: row.content_type,
					status: row.status,
					bytes: row.bytes,
					units: 0,
				},
				unit: row.unit,
				label: row.label,
				excerpt: collapse(row.excerpt.as_deref().unwrap_or_default()),
			});
			if hits.len() == limit {
				break;
			}
		}
		Ok(hits)
	}

	/// A library file kept as it is, by its path and the digest of its bytes.
	pub(crate) async fn library_file(
		&self,
		path: &str,
		sha256: &str,
	) -> sqlx::Result<Option<Source>> {
		sqlx::query_as!(
			Source,
			r#"
			SELECT id, url, final_url, origin AS "origin: Origin", fetched_at, published_at,
			       path, title, content_type, status, bytes,
			       (SELECT count(*) FROM pages p WHERE p.source_id = sources.id) AS "units: i64"
			FROM sources
			WHERE path = ?1 AND sha256 = ?2
			ORDER BY id DESC
			LIMIT 1
			"#,
			path,
			sha256
		)
		.fetch_optional(&self.pool)
		.await
	}

	/// How many files the library holds.
	async fn library_count(&self) -> sqlx::Result<i64> {
		sqlx::query_scalar!(
			r#"SELECT count(*) AS "count: i64" FROM sources WHERE origin = 'library'"#
		)
		.fetch_one(&self.pool)
		.await
	}

	/// The unit of the source `id` that matches `pattern` best.
	pub(crate) async fn best(&self, id: i64, pattern: &str) -> sqlx::Result<Option<Page>> {
		sqlx::query_as!(
			Page,
			r#"
			SELECT p.unit, p.label, p.text
			FROM pages_fts
			JOIN pages p ON p.id = pages_fts.rowid
			WHERE pages_fts MATCH ?1 AND p.source_id = ?2
			ORDER BY bm25(pages_fts)
			LIMIT 1
			"#,
			pattern,
			id
		)
		.fetch_optional(&self.pool)
		.await
	}

	/// A found source, with its units.
	async fn stored(&self, source: Option<Source>) -> sqlx::Result<Option<Stored>> {
		let Some(source) = source else {
			return Ok(None);
		};
		let units = sqlx::query_as!(
			Page,
			r#"SELECT unit, label, text FROM pages WHERE source_id = ?1 ORDER BY unit"#,
			source.id
		)
		.fetch_all(&self.pool)
		.await?;
		Ok(Some(Stored { source, units }))
	}

	/// Remove the oldest sources until the units take up no more than [`CAP_BYTES`] and the
	/// library no more than [`LIBRARY_FILES`] files: for the count a library file goes, whoever
	/// fetched the rest.
	async fn make_room(&self) -> sqlx::Result<()> {
		for _ in 0..REMOVED_AT_ONCE {
			let used = sqlx::query_scalar!(
				r#"SELECT coalesce(sum(length(CAST(text AS BLOB))), 0) AS "used: i64" FROM pages"#
			)
			.fetch_one(&self.pool)
			.await?;
			let over_bytes = used > CAP_BYTES;
			if !over_bytes && self.library_count().await? <= LIBRARY_FILES {
				return Ok(());
			}
			let oldest = sqlx::query_scalar!(
				r#"SELECT id FROM sources WHERE (?1 IS NULL OR origin = ?1) ORDER BY fetched_at, id LIMIT 1"#,
				if over_bytes { None } else { Some("library") }
			)
			.fetch_optional(&self.pool)
			.await?;
			let Some(oldest) = oldest else {
				return Ok(());
			};
			// The units go first, in a transaction: a test's file may not enforce the reference.
			let mut tx = self.pool.begin().await?;
			sqlx::query!(r#"DELETE FROM pages WHERE source_id = ?1"#, oldest)
				.execute(&mut *tx)
				.await?;
			sqlx::query!(r#"DELETE FROM sources WHERE id = ?1"#, oldest)
				.execute(&mut *tx)
				.await?;
			tx.commit().await?;
		}
		Ok(())
	}
}

/// A search over stored units: each word a phrase, any of them, ranked by how many it has.
/// `None` when none of the words can be searched on.
pub(crate) fn pattern(query: &str) -> Option<String> {
	let terms = terms(query);
	(!terms.is_empty()).then(|| {
		terms
			.iter()
			.map(|term| phrase(term))
			.collect::<Vec<_>>()
			.join(" OR ")
	})
}

/// A page's text in blocks of about [`BLOCK_CHARS`] characters, each cut where a paragraph ends,
/// so that a search can point into a long page. A short page is one block.
pub(crate) fn blocks(text: &str) -> Vec<Unit> {
	let mut units: Vec<Unit> = Vec::new();
	let (mut start, mut at, mut held) = (0, 0, 0);
	for paragraph in text.split_inclusive("\n\n") {
		at += paragraph.len();
		held += paragraph.chars().count();
		if held >= BLOCK_CHARS {
			push_block(&mut units, text[start..at].trim());
			start = at;
			held = 0;
		}
	}
	if start < text.len() || units.is_empty() {
		push_block(&mut units, text[start..].trim());
	}
	units
}

fn push_block(units: &mut Vec<Unit>, text: &str) {
	units.push(Unit {
		label: format!("block {}", units.len() + 1),
		text: text.to_string(),
	});
}

/// A LIKE pattern that takes `prefix` as it is written.
fn escape_like(prefix: &str) -> String {
	let mut out = String::with_capacity(prefix.len());
	for c in prefix.chars() {
		if matches!(c, '%' | '_' | '\\') {
			out.push('\\');
		}
		out.push(c);
	}
	out
}

fn collapse(text: &str) -> String {
	text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
	use sqlx::SqlitePool;

	use super::*;

	fn app(pool: SqlitePool) -> Store {
		Store::on(pool, "/work/app")
	}

	fn page<'a>(
		url: &'a str,
		title: &'a str,
		units: &'a [(&'a str, &'a str)],
	) -> NewSource<'a> {
		NewSource {
			url,
			final_url: url,
			origin: Origin::Web,
			published_at: "",
			path: "",
			title,
			content_type: "text/html",
			sha256: "0000".to_string(),
			status: 200,
			bytes: 1_000,
			units: units
				.iter()
				.map(|(label, text)| Unit {
					label: label.to_string(),
					text: text.to_string(),
				})
				.collect(),
		}
	}

	#[sqlx::test]
	async fn a_source_is_kept_in_units_found_by_words_and_read_again(pool: SqlitePool) {
		let store = app(pool);
		assert_eq!(store.count().await.unwrap(), 0);
		assert!(
			store
				.latest("https://a.test/isr", Duration::from_secs(60))
				.await
				.unwrap()
				.is_none()
		);

		let first = store
			.put(&page(
				"https://a.test/isr",
				"Collection plans",
				&[
					(
						"block 1",
						"A collection plan lists each discipline against the target.",
					),
					("block 2", "An indicator is watched until it changes."),
				],
			))
			.await
			.unwrap();
		assert_eq!(first, 1);
		let second = store
			.put(&page(
				"https://a.test/budget",
				"Budget",
				&[(
					"block 1",
					"The budget requests twelve hulls in the shipbuilding account.",
				)],
			))
			.await
			.unwrap();
		assert_eq!(second, 2);
		assert_eq!(store.count().await.unwrap(), 2);

		let stored = store
			.latest("https://a.test/isr", Duration::from_secs(60))
			.await
			.unwrap()
			.unwrap();
		assert_eq!(stored.source.units, 2);
		assert_eq!(
			stored.units[1].text,
			"An indicator is watched until it changes."
		);
		let today = date_of(&now()).unwrap().to_string();
		assert_eq!(
			stored.source.line(),
			format!("[S1] Collection plans · https://a.test/isr · web · fetched {today}")
		);
		assert!(store.by_id(99).await.unwrap().is_none());

		// A source is listed once, by its best unit.
		let hits = store
			.find_sources(&pattern("hulls budget").unwrap(), None, None, 5, None)
			.await
			.unwrap();
		assert_eq!(hits.len(), 1);
		assert_eq!(hits[0].source.id, second);
		assert_eq!(hits[0].label, "block 1");
		assert!(hits[0].excerpt.contains("hulls"), "{}", hits[0].excerpt);
		assert_eq!(
			store
				.find_sources(&pattern("indicator plan").unwrap(), None, None, 5, None)
				.await
				.unwrap()
				.len(),
			1
		);
		// Within one source, the unit that matches.
		let hits = store
			.find_sources(&pattern("indicator").unwrap(), Some(first), None, 5, None)
			.await
			.unwrap();
		assert_eq!((hits[0].source.id, hits[0].unit), (first, 2));
		assert!(
			store
				.find_sources(&pattern("hulls").unwrap(), Some(first), None, 5, None)
				.await
				.unwrap()
				.is_empty()
		);
		assert_eq!(
			store
				.best(first, &pattern("indicator").unwrap())
				.await
				.unwrap()
				.map(|p| p.unit),
			Some(2)
		);
		// A library file is found by its words, and only under its folder when asked.
		let book = store
			.put(&NewSource {
				path: "docs/budget.pdf",
				origin: Origin::Library,
				..page(
					"file://docs/budget.pdf",
					"Budget book",
					&[("page 1", "Twelve hulls are requested.")],
				)
			})
			.await
			.unwrap();
		assert_eq!(
			store
				.find_sources(&pattern("hulls").unwrap(), None, Some("docs/"), 5, None)
				.await
				.unwrap()
				.len(),
			1
		);
		assert!(
			store
				.find_sources(&pattern("hulls").unwrap(), None, Some("nope/"), 5, None)
				.await
				.unwrap()
				.is_empty()
		);
		// The library alone, when asked.
		let found = store
			.find_sources(
				&pattern("hulls").unwrap(),
				None,
				None,
				5,
				Some(Origin::Library),
			)
			.await
			.unwrap();
		assert_eq!(found.len(), 1);
		assert_eq!(
			(found[0].source.id, found[0].label.as_str()),
			(book, "page 1")
		);
		assert!(
			store
				.find_sources(
					&pattern("indicator").unwrap(),
					None,
					None,
					5,
					Some(Origin::Library)
				)
				.await
				.unwrap()
				.is_empty()
		);
		// A library file is found again by its path and the digest of its bytes.
		let again = store
			.library_file("docs/budget.pdf", "0000")
			.await
			.unwrap()
			.unwrap();
		assert_eq!(
			(again.id, again.units, again.origin),
			(book, 1, Origin::Library)
		);
		assert!(
			store
				.library_file("docs/budget.pdf", "1111")
				.await
				.unwrap()
				.is_none()
		);
		assert_eq!(
			store
				.recent_sources(2)
				.await
				.unwrap()
				.iter()
				.map(|source| source.id)
				.collect::<Vec<_>>(),
			vec![book, second]
		);

		// A copy older than asked for is not served.
		sqlx::query("UPDATE sources SET fetched_at = '2020-01-01T00:00:00Z'")
			.execute(&store.pool)
			.await
			.unwrap();
		assert!(
			store
				.latest("https://a.test/isr", Duration::from_secs(3_600))
				.await
				.unwrap()
				.is_none()
		);
	}

	#[sqlx::test]
	async fn past_five_hundred_files_the_oldest_library_file_goes(pool: SqlitePool) {
		let store = app(pool);
		fn file(path: &str) -> NewSource<'_> {
			NewSource {
				path,
				origin: Origin::Library,
				..page("", "", &[("whole", "A file of the library.")])
			}
		}
		let paths: Vec<String> = (0..=LIBRARY_FILES)
			.map(|n| format!("docs/file{n}.txt"))
			.collect();
		let mut kept = Vec::new();
		for path in &paths[..LIBRARY_FILES as usize] {
			kept.push(store.put(&file(path)).await.unwrap());
		}
		let web = store
			.put(&page(
				"https://a.test/one",
				"One",
				&[("block 1", "A page of the web.")],
			))
			.await
			.unwrap();
		// Full, and nothing is removed.
		assert_eq!(store.library_count().await.unwrap(), LIBRARY_FILES);
		store.make_room().await.unwrap();
		assert_eq!(store.count().await.unwrap() as i64, LIBRARY_FILES + 1);

		// The next file makes room for itself: the library's oldest, and no page of the web.
		store
			.put(&file(&paths[LIBRARY_FILES as usize]))
			.await
			.unwrap();
		assert_eq!(store.library_count().await.unwrap(), LIBRARY_FILES);
		assert!(store.by_id(kept[0]).await.unwrap().is_none());
		assert!(store.by_id(kept[1]).await.unwrap().is_some());
		assert!(store.by_id(web).await.unwrap().is_some());
	}

	#[test]
	fn a_page_is_cut_into_blocks_where_a_paragraph_ends() {
		let paragraph = "word ".repeat(90) + "\n\n";
		let text = paragraph.repeat(100);
		let units = blocks(&text);
		assert!(units.len() > 1, "{} blocks", units.len());
		for unit in &units {
			assert!(unit.text.chars().count() <= 4_500 + 500, "{}", unit.label);
			assert!(!unit.text.ends_with("\n\n"));
		}
		assert_eq!(units[0].label, "block 1");
		assert_eq!(
			units.last().unwrap().label,
			format!("block {}", units.len())
		);
		// Every character of the page is in a block.
		let joined = units
			.iter()
			.map(|unit| unit.text.as_str())
			.collect::<Vec<_>>()
			.join(" ");
		assert_eq!(
			joined.split_whitespace().count(),
			text.split_whitespace().count()
		);

		let one = blocks("Short page.\n\nOne paragraph.");
		assert_eq!(one.len(), 1);
		assert_eq!(one[0].text, "Short page.\n\nOne paragraph.");
		assert!(blocks("").len() == 1);
	}

	#[test]
	fn a_search_takes_each_word_as_a_phrase() {
		assert_eq!(
			pattern("hulls AND \"budget\"").unwrap(),
			"\"hulls\" OR \"budget\""
		);
		assert_eq!(pattern("the and of"), None);
		assert_eq!(escape_like("a_b%c"), "a\\_b\\%c");
	}

	#[sqlx::test]
	async fn a_daily_allowance_is_counted_by_its_day_and_its_source(pool: SqlitePool) {
		let store = Store::on(pool, "/work/app");
		assert_eq!(store.spent("sam_gov").await.unwrap(), 0);
		for _ in 0..8 {
			store.spend("sam_gov", 1).await.unwrap();
		}
		store.spend("another", 3).await.unwrap();
		assert_eq!(store.spent("sam_gov").await.unwrap(), 8);
		assert_eq!(store.spent("another").await.unwrap(), 3);
		// Another day is another count.
		sqlx::query!(
			r#"INSERT INTO api_calls (day, source, calls) VALUES ('1999-01-01', 'sam_gov', 5)"#
		)
		.execute(&store.pool)
		.await
		.unwrap();
		assert_eq!(store.spent("sam_gov").await.unwrap(), 8);
		assert_eq!(today().len(), 10);
	}
}
