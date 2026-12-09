use sqlx::SqlitePool;

use super::*;

fn app(pool: SqlitePool) -> Store {
	Store::on(pool, "/work/app")
}

#[sqlx::test]
async fn a_watch_is_named_once_listed_by_name_and_removed_with_its_items(pool: SqlitePool) {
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
