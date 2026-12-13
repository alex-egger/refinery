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
pub enum Origin {
	Web,
	Wayback,
	Feed,
	Library,
	Api,
}

impl Origin {
	pub fn name(self) -> &'static str {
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
pub struct Unit {
	pub label: String,
	pub text: String,
}

/// A source to keep, and its text in units.
pub struct NewSource<'a> {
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
pub struct Source {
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
	pub fn line(&self) -> String {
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
pub struct Page {
	pub unit: i64,
	pub label: String,
	pub text: String,
}

/// A source with its units.
#[derive(Debug, Clone)]
pub struct Stored {
	pub source: Source,
	pub units: Vec<Page>,
}

impl Stored {
	/// The whole of what was fetched, its units in order.
	pub fn whole(&self) -> String {
		self.units
			.iter()
			.map(|unit| unit.text.as_str())
			.collect::<Vec<_>>()
			.join("\n\n")
	}
}

/// What a search found: a source, and the unit of it that matched best.
#[derive(Debug, Clone)]
pub struct Hit {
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
	pub fn put<'a>(
		&'a self,
		source: &'a NewSource<'a>,
	) -> refinery_base::BoxedFuture<'a, sqlx::Result<i64>> {
		std::boxed::Box::pin(self.put_chain(source))
	}

	async fn put_chain(&self, source: &NewSource<'_>) -> sqlx::Result<i64> {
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
	pub fn latest<'a>(
		&'a self,
		url: &'a str,
		within: Duration,
	) -> refinery_base::BoxedFuture<'a, sqlx::Result<Option<Stored>>> {
		std::boxed::Box::pin(self.latest_chain(url, within))
	}

	async fn latest_chain(&self, url: &str, within: Duration) -> sqlx::Result<Option<Stored>> {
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
	pub fn by_id<'a>(
		&'a self,
		id: i64,
	) -> refinery_base::BoxedFuture<'a, sqlx::Result<Option<Stored>>> {
		std::boxed::Box::pin(self.by_id_chain(id))
	}

	async fn by_id_chain(&self, id: i64) -> sqlx::Result<Option<Stored>> {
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
	pub fn recent_sources<'a>(
		&'a self,
		limit: usize,
	) -> refinery_base::BoxedFuture<'a, sqlx::Result<Vec<Source>>> {
		std::boxed::Box::pin(self.recent_sources_chain(limit))
	}

	async fn recent_sources_chain(&self, limit: usize) -> sqlx::Result<Vec<Source>> {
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
	pub fn count<'a>(&'a self) -> refinery_base::BoxedFuture<'a, sqlx::Result<i64>> {
		std::boxed::Box::pin(self.count_chain())
	}

	async fn count_chain(&self) -> sqlx::Result<i64> {
		Ok(
			sqlx::query!(r#"SELECT count(*) AS "count: i64" FROM sources"#)
				.fetch_one(&self.pool)
				.await?
				.count,
		)
	}

	/// What a source with a daily allowance has spent today, by the UTC date.
	pub fn spent<'a>(
		&'a self,
		source: &'a str,
	) -> refinery_base::BoxedFuture<'a, sqlx::Result<i64>> {
		std::boxed::Box::pin(self.spent_chain(source))
	}

	async fn spent_chain(&self, source: &str) -> sqlx::Result<i64> {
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
	pub fn spend<'a>(
		&'a self,
		source: &'a str,
		calls: i64,
	) -> refinery_base::BoxedFuture<'a, sqlx::Result<()>> {
		std::boxed::Box::pin(self.spend_chain(source, calls))
	}

	async fn spend_chain(&self, source: &str, calls: i64) -> sqlx::Result<()> {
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
	pub fn find_sources<'a>(
		&'a self,
		pattern: &'a str,
		within: Option<i64>,
		under: Option<&'a str>,
		limit: usize,
		of: Option<Origin>,
	) -> refinery_base::BoxedFuture<'a, sqlx::Result<Vec<Hit>>> {
		std::boxed::Box::pin(self.find_sources_chain(pattern, within, under, limit, of))
	}

	async fn find_sources_chain(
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
	pub fn library_file<'a>(
		&'a self,
		path: &'a str,
		sha256: &'a str,
	) -> refinery_base::BoxedFuture<'a, sqlx::Result<Option<Source>>> {
		std::boxed::Box::pin(self.library_file_chain(path, sha256))
	}

	async fn library_file_chain(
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
pub fn pattern(query: &str) -> Option<String> {
	let terms = terms(query);
	(!terms.is_empty()).then(|| {
		terms
			.iter()
			.map(|term| phrase(term))
			.collect::<Vec<_>>()
			.join(" OR ")
	})
}

/// A page's text in blocks of about BLOCK_CHARS characters, each cut where a paragraph ends,
/// so that a search can point into a long page. A short page is one block.
pub fn blocks(text: &str) -> Vec<Unit> {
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
mod tests;
