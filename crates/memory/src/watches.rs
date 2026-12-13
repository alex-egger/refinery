//! The watches and the items a run has seen: what makes a run know what is new.

use std::collections::HashSet;

use super::{Store, now};

/// What a watch watches. A kind is a source that can be asked again the same way.
#[derive(Debug, Clone, Copy, PartialEq, Eq, sqlx::Type)]
#[sqlx(rename_all = "snake_case")]
pub enum WatchKind {
	Feed,
	Page,
	Search,
	Gdelt,
}

impl WatchKind {
	/// The word `watch add` takes for it.
	pub fn parse(word: &str) -> Option<Self> {
		match word.trim().to_ascii_lowercase().as_str() {
			"feed" | "rss" | "atom" => Some(Self::Feed),
			"page" | "webpage" => Some(Self::Page),
			"search" | "query" => Some(Self::Search),
			"gdelt" | "news" => Some(Self::Gdelt),
			_ => None,
		}
	}

	pub(crate) fn name(self) -> &'static str {
		match self {
			Self::Feed => "feed",
			Self::Page => "page",
			Self::Search => "search",
			Self::Gdelt => "gdelt",
		}
	}
}

impl std::fmt::Display for WatchKind {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.write_str(self.name())
	}
}

/// One watch, as the list and a run name it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Watch {
	pub id: i64,
	pub name: String,
	pub kind: WatchKind,
	pub target: String,
	pub site: String,
	pub interval_minutes: i64,
	/// When the last run ended, empty until one did.
	pub last_run: String,
	/// How the `gdelt` kind's last run counted its articles, by day.
	pub last_volume: String,
}

/// An item a run saw, as it is kept: a feed item, a page's digest, an article.
pub struct Seen<'a> {
	/// A guid, a digest or an address: what makes the item itself.
	pub key: &'a str,
	pub title: &'a str,
	pub url: &'a str,
	pub published_at: &'a str,
}

impl Store {
	/// Name a watch. `None` when the name is taken: a name is how a run and `/watch` say which.
	pub fn add_watch<'a>(
		&'a self,
		name: &'a str,
		kind: WatchKind,
		target: &'a str,
		site: &'a str,
		interval_minutes: i64,
	) -> refinery_base::BoxedFuture<'a, sqlx::Result<Option<i64>>> {
		std::boxed::Box::pin(self.add_watch_chain(name, kind, target, site, interval_minutes))
	}

	async fn add_watch_chain(
		&self,
		name: &str,
		kind: WatchKind,
		target: &str,
		site: &str,
		interval_minutes: i64,
	) -> sqlx::Result<Option<i64>> {
		let kept = sqlx::query!(
			r#"
			INSERT INTO watches (name, kind, target, site, interval_minutes, created_at)
			VALUES (?1, ?2, ?3, ?4, ?5, ?6)
			ON CONFLICT (name) DO NOTHING
			RETURNING id
			"#,
			name,
			kind as WatchKind,
			target,
			site,
			interval_minutes,
			now()
		)
		.fetch_optional(&self.pool)
		.await?;
		Ok(kept.map(|kept| kept.id))
	}

	/// Every watch, by name.
	pub fn watches<'a>(&'a self) -> refinery_base::BoxedFuture<'a, sqlx::Result<Vec<Watch>>> {
		std::boxed::Box::pin(self.watches_chain())
	}

	async fn watches_chain(&self) -> sqlx::Result<Vec<Watch>> {
		sqlx::query_as!(
			Watch,
			r#"
			SELECT id, name, kind AS "kind: WatchKind", target, site, interval_minutes,
			       last_run, last_volume
			FROM watches
			ORDER BY name
			"#
		)
		.fetch_all(&self.pool)
		.await
	}

	/// The watch of that name, when there is one.
	pub fn watch_named<'a>(
		&'a self,
		name: &'a str,
	) -> refinery_base::BoxedFuture<'a, sqlx::Result<Option<Watch>>> {
		std::boxed::Box::pin(self.watch_named_chain(name))
	}

	async fn watch_named_chain(&self, name: &str) -> sqlx::Result<Option<Watch>> {
		sqlx::query_as!(
			Watch,
			r#"
			SELECT id, name, kind AS "kind: WatchKind", target, site, interval_minutes,
			       last_run, last_volume
			FROM watches
			WHERE name = ?1
			"#,
			name
		)
		.fetch_optional(&self.pool)
		.await
	}

	/// Take a watch and the items it saw with it. `false` when no watch of that name is here.
	pub fn remove_watch<'a>(
		&'a self,
		name: &'a str,
	) -> refinery_base::BoxedFuture<'a, sqlx::Result<bool>> {
		std::boxed::Box::pin(self.remove_watch_chain(name))
	}

	async fn remove_watch_chain(&self, name: &str) -> sqlx::Result<bool> {
		let gone = sqlx::query!(r#"DELETE FROM watches WHERE name = ?1 RETURNING id"#, name)
			.fetch_optional(&self.pool)
			.await?;
		Ok(gone.is_some())
	}

	/// The keys of everything a watch has seen, so a run knows what is new.
	pub fn seen_keys<'a>(
		&'a self,
		watch_id: i64,
	) -> refinery_base::BoxedFuture<'a, sqlx::Result<HashSet<String>>> {
		std::boxed::Box::pin(self.seen_keys_chain(watch_id))
	}

	async fn seen_keys_chain(&self, watch_id: i64) -> sqlx::Result<HashSet<String>> {
		let rows = sqlx::query!(
			r#"SELECT key FROM watch_items WHERE watch_id = ?1"#,
			watch_id
		)
		.fetch_all(&self.pool)
		.await?;
		Ok(rows.into_iter().map(|row| row.key).collect())
	}

	/// What a run ended with: each item kept that was not there before, `None` in the place of
	/// one the watch had seen, and the run's time and volume written on the watch itself. `at`
	/// is the run's own time, so that the next due is counted from it, not from this write. The
	/// answers come in the order of `items`.
	pub fn record_run<'a>(
		&'a self,
		watch_id: i64,
		at: &'a str,
		volume: &'a str,
		items: &'a [Seen<'a>],
	) -> refinery_base::BoxedFuture<'a, sqlx::Result<Vec<Option<i64>>>> {
		std::boxed::Box::pin(self.record_run_chain(watch_id, at, volume, items))
	}

	async fn record_run_chain(
		&self,
		watch_id: i64,
		at: &str,
		volume: &str,
		items: &[Seen<'_>],
	) -> sqlx::Result<Vec<Option<i64>>> {
		let mut kept = Vec::with_capacity(items.len());
		for item in items {
			let row = sqlx::query!(
				r#"
				INSERT INTO watch_items (watch_id, key, title, url, published_at, seen_at)
				VALUES (?1, ?2, ?3, ?4, ?5, ?6)
				ON CONFLICT (watch_id, key) DO NOTHING
				RETURNING id
				"#,
				watch_id,
				item.key,
				item.title,
				item.url,
				item.published_at,
				at
			)
			.fetch_optional(&self.pool)
			.await?;
			kept.push(row.and_then(|row| row.id));
		}
		sqlx::query!(
			r#"UPDATE watches SET last_run = ?2, last_volume = ?3 WHERE id = ?1"#,
			watch_id,
			at,
			volume
		)
		.execute(&self.pool)
		.await?;
		Ok(kept)
	}
}

#[cfg(test)]
mod tests;
