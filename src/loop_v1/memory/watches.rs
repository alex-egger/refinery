//! The watches and the items a run has seen: what makes a run know what is new.

use std::collections::HashSet;

use super::{Store, now};

/// What a watch watches. A kind is a source that can be asked again the same way.
#[derive(Debug, Clone, Copy, PartialEq, Eq, sqlx::Type)]
#[sqlx(rename_all = "snake_case")]
pub(crate) enum WatchKind {
	Feed,
	Page,
	Search,
	Gdelt,
}

impl WatchKind {
	/// The word `watch add` takes for it.
	pub(crate) fn parse(word: &str) -> Option<Self> {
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
pub(crate) struct Watch {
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
pub(crate) struct Seen<'a> {
	/// A guid, a digest or an address: what makes the item itself.
	pub key: &'a str,
	pub title: &'a str,
	pub url: &'a str,
	pub published_at: &'a str,
}

impl Store {
	/// Name a watch. `None` when the name is taken: a name is how a run and `/watch` say which.
	pub(crate) async fn add_watch(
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
	pub(crate) async fn watches(&self) -> sqlx::Result<Vec<Watch>> {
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
	pub(crate) async fn watch_named(&self, name: &str) -> sqlx::Result<Option<Watch>> {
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
	pub(crate) async fn remove_watch(&self, name: &str) -> sqlx::Result<bool> {
		let gone = sqlx::query!(r#"DELETE FROM watches WHERE name = ?1 RETURNING id"#, name)
			.fetch_optional(&self.pool)
			.await?;
		Ok(gone.is_some())
	}

	/// The keys of everything a watch has seen, so a run knows what is new.
	pub(crate) async fn seen_keys(&self, watch_id: i64) -> sqlx::Result<HashSet<String>> {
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
	pub(crate) async fn record_run(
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
mod tests {
	use sqlx::SqlitePool;

	use super::*;

	fn app(pool: SqlitePool) -> Store {
		Store::on(pool, "/work/app")
	}

	#[sqlx::test]
	async fn a_watch_is_named_once_listed_by_name_and_removed_with_its_items(
		pool: SqlitePool,
	) {
		let store = app(pool);
		assert!(store.watches().await.unwrap().is_empty());
		let first = store
			.add_watch("coastguard", WatchKind::Feed, "https://a.test/rss", "", 15)
			.await
			.unwrap()
			.unwrap();
		assert_eq!(first, 1);
		assert!(
			store
				.add_watch("coastguard", WatchKind::Page, "https://b.test/", "", 30)
				.await
				.unwrap()
				.is_none(),
			"a name is taken once"
		);
		let second = store
			.add_watch("drones", WatchKind::Gdelt, "drone strikes", "", 60)
			.await
			.unwrap()
			.unwrap();

		let all = store.watches().await.unwrap();
		assert_eq!(
			all.iter()
				.map(|watch| watch.name.as_str())
				.collect::<Vec<_>>(),
			vec!["coastguard", "drones"]
		);
		assert_eq!(all[0].kind, WatchKind::Feed);
		assert_eq!(all[0].interval_minutes, 15);
		assert_eq!(all[1].kind, WatchKind::Gdelt);
		assert_eq!(all[1].last_run, "", "nothing has run yet");
		let named = store.watch_named("drones").await.unwrap().unwrap();
		assert_eq!(named.id, second);
		assert_eq!(named.target, "drone strikes");
		assert!(store.watch_named("missing").await.unwrap().is_none());

		assert!(store.remove_watch("coastguard").await.unwrap());
		assert!(!store.remove_watch("coastguard").await.unwrap());
		assert!(store.watches().await.unwrap().len() == 1);
	}

	#[sqlx::test]
	async fn a_run_keeps_what_is_new_once_and_answers_what_was(pool: SqlitePool) {
		let store = app(pool);
		let watch = store
			.add_watch("feed", WatchKind::Feed, "https://a.test/rss", "", 15)
			.await
			.unwrap()
			.unwrap();
		assert!(store.seen_keys(watch).await.unwrap().is_empty());

		let first = vec![
			Seen {
				key: "https://a.test/one",
				title: "First",
				url: "https://a.test/one",
				published_at: "2026-12-05T09:00:00Z",
			},
			Seen {
				key: "https://a.test/two",
				title: "Second",
				url: "https://a.test/two",
				published_at: "",
			},
		];
		let kept = store
			.record_run(watch, "2026-12-05T09:00:00Z", "", &first)
			.await
			.unwrap();
		assert_eq!(kept, vec![Some(1), Some(2)]);
		assert_eq!(store.seen_keys(watch).await.unwrap().len(), 2);

		// The same items again are none of them new, wherever they sit in the list.
		let again = vec![
			Seen {
				key: "https://a.test/two",
				title: "Second",
				url: "https://a.test/two",
				published_at: "",
			},
			Seen {
				key: "https://a.test/three",
				title: "Third",
				url: "https://a.test/three",
				published_at: "",
			},
		];
		let kept = store
			.record_run(watch, "2026-12-05T09:10:00Z", "", &again)
			.await
			.unwrap();
		// None where the watch had seen the item; the new one's number is past the first two,
		// and past the number the conflicted insert spent.
		assert_eq!(
			kept.iter().map(Option::is_some).collect::<Vec<_>>(),
			vec![false, true]
		);
		assert!(kept[1].unwrap() > 2);

		// The run's time is on the watch, and the volume line with it.
		store
			.record_run(watch, "2026-12-05T09:20:00Z", "", &[])
			.await
			.unwrap();
		let named = store.watch_named("feed").await.unwrap().unwrap();
		assert_eq!(named.last_run, "2026-12-05T09:20:00Z");
		let volume = store
			.record_run(
				watch,
				"2026-12-05T09:30:00Z",
				"matched 12: 2026-12-05 x10, 2026-12-04 x2",
				&[],
			)
			.await
			.unwrap();
		assert!(volume.is_empty());
		let named = store.watch_named("feed").await.unwrap().unwrap();
		assert_eq!(
			named.last_volume,
			"matched 12: 2026-12-05 x10, 2026-12-04 x2"
		);

		// Removing the watch takes its items with it.
		assert!(store.remove_watch("feed").await.unwrap());
		assert!(store.seen_keys(watch).await.unwrap().is_empty());
	}

	#[test]
	fn every_kind_is_read_by_its_word_and_named_by_its_own() {
		assert_eq!(WatchKind::parse(" feed "), Some(WatchKind::Feed));
		assert_eq!(WatchKind::parse("atom"), Some(WatchKind::Feed));
		assert_eq!(WatchKind::parse("Page"), Some(WatchKind::Page));
		assert_eq!(WatchKind::parse("query"), Some(WatchKind::Search));
		assert_eq!(WatchKind::parse("gdelt"), Some(WatchKind::Gdelt));
		assert_eq!(WatchKind::parse("news"), Some(WatchKind::Gdelt));
		assert_eq!(WatchKind::parse("a person"), None);
		for kind in [
			WatchKind::Feed,
			WatchKind::Page,
			WatchKind::Search,
			WatchKind::Gdelt,
		] {
			assert_eq!(WatchKind::parse(kind.name()), Some(kind));
		}
	}
}
