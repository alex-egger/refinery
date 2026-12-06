//! Tests for the watch tool: its actions, the due arithmetic, and the runs over a feed,
//! a page and a query.

use std::{
	io::{Read, Write},
	sync::Arc,
	time::Duration,
};

use super::run::{changed_lines, run_due, run_named, run_one, volume_line};
use super::*;
use crate::loop_v1::memory::{TAKEN, install_for_tests, reset_for_tests};
use crate::loop_v1::tools::http::standin;

/// 2026-12-06T02:03:00Z.
const NOW: i64 = 1_796_522_580;
const STAMP: &str = "2026-12-06T02:03:00Z";

/// Every test that touches the installed file takes its turn: a sibling reading the file
/// another test installed would do so on that test's pool.
fn turn() -> std::sync::MutexGuard<'static, ()> {
	TAKEN.lock().unwrap_or_else(|error| error.into_inner())
}

const RSS: &str = r#"<?xml version="1.0"?><rss version="2.0"><channel>
<title>Coast Guard &amp; acquisitions</title><link>https://a.test/</link>
<item><title>Cutter contract awarded</title><link>https://a.test/cutter</link><description><![CDATA[The service awards <b>12 hulls</b> to a yard.]]></description><pubDate>Mon, 01 Dec 2026 10:00:00 GMT</pubDate></item>
<item><title>Second item</title><link>https://a.test/second</link><description>More of the same.</description><pubDate>Tue, 02 Dec 2026 11:00:00 GMT</pubDate></item>
</channel></rss>"#;

/// The feed at `/rss` on this machine, and what was asked of it.
fn feed_site() -> String {
	let (base, _seen) = standin::serve(vec![standin::route(
		"/rss",
		200,
		"application/rss+xml",
		RSS,
	)]);
	base
}

/// A store on a file of its own, installed, so the tool's own paths find it.
async fn opened() -> Arc<Store> {
	let pool = sqlx::sqlite::SqlitePoolOptions::new()
		.max_connections(1)
		.connect("sqlite::memory:")
		.await
		.unwrap();
	crate::loop_v1::memory::MIGRATOR.run(&pool).await.unwrap();
	let store = Arc::new(Store::on(pool, "/work/app"));
	install_for_tests(Arc::clone(&store));
	store
}

fn watch_args(action: &str, name: &str, kind: &str, target: &str) -> WatchArgs {
	WatchArgs {
		action: action.to_string(),
		name: (!name.is_empty()).then(|| name.to_string()),
		kind: (!kind.is_empty()).then(|| kind.to_string()),
		target: (!target.is_empty()).then(|| target.to_string()),
		site: None,
		ask: None,
		interval_minutes: None,
	}
}

fn feed_watch(id: i64, target: &str, last_run: &str) -> Watch {
	Watch {
		id,
		name: "coastguard".to_string(),
		kind: WatchKind::Feed,
		target: target.to_string(),
		site: String::new(),
		interval_minutes: 15,
		last_run: last_run.to_string(),
		last_volume: String::new(),
	}
}

#[tokio::test]
async fn without_a_file_open_every_action_is_one_sentence() {
	let _turn = turn();
	for action in ["add", "list", "run", "remove"] {
		let said = watch_in(
			&watch_args(action, "coastguard", "feed", "https://a.test/rss"),
			&search::Endpoints::live(),
			&Keys::default(),
			None,
			NOW,
		)
		.await
		.expect_err("no file")
		.to_string();
		assert!(
			said.contains("watch keeps its watches in the memory file, and none is open"),
			"{action}: {said}"
		);
	}
}

#[tokio::test]
async fn a_feed_run_keeps_the_new_items_and_the_next_run_says_there_are_none() {
	let _turn = turn();
	let base = feed_site();
	let store = opened().await;
	let said = watch_in(
		&watch_args("add", "coastguard", "feed", &format!("{base}/rss")),
		&search::Endpoints::live(),
		&Keys::default(),
		Some(Arc::clone(&store)),
		NOW,
	)
	.await
	.unwrap_or_else(|error| panic!("{error}"));
	assert!(
		said.starts_with("watch: named coastguard · feed · every 15 minutes · "),
		"{said}"
	);
	let named = store.watch_named("coastguard").await.unwrap().unwrap();
	let ran = run_one(
		&named,
		&store,
		&search::Endpoints::live(),
		&Keys::default(),
		NOW,
	)
	.await
	.unwrap_or_else(|error| panic!("{error}"));
	assert!(
		ran.text.starts_with(&format!(
			"coastguard · feed · 2 new of 2 in the feed · RSS 2.0 at 127.0.0.1 · asked \
			 {STAMP} · first run"
		)),
		"{}",
		ran.text
	);
	assert!(
		ran.text.contains(
			"[S1] Cutter contract awarded · https://a.test/cutter · published \
			 2026-12-01T10:00:00Z"
		),
		"{}",
		ran.text
	);
	assert!(
		ran.text
			.ends_with("a feed is what receivers heard, not everything the site published"),
		"{}",
		ran.text
	);
	assert!(ran.noteworthy);
	let stored = store
		.latest("https://a.test/cutter", Duration::from_secs(60))
		.await
		.unwrap()
		.unwrap();
	assert_eq!(stored.source.title, "Cutter contract awarded");

	// The run is on the watch, so it is no longer due, and the next run is not new.
	let named = store.watch_named("coastguard").await.unwrap().unwrap();
	assert!(!named.last_run.is_empty());
	assert!(!is_due(&named, NOW));
	assert!(is_due(&named, NOW + 16 * 60));
	let ran = run_one(
		&named,
		&store,
		&search::Endpoints::live(),
		&Keys::default(),
		NOW + 60,
	)
	.await
	.unwrap_or_else(|error| panic!("{error}"));
	assert!(
		ran.text.contains(" · 0 new of 2 in the feed · "),
		"{}",
		ran.text
	);
	assert!(!ran.noteworthy);
	reset_for_tests();
}

#[tokio::test]
async fn a_watch_that_stays_silent_says_which_one() {
	let _turn = turn();
	let store = opened().await;
	store
		.add_watch("coastguard", WatchKind::Feed, "https://a.test/rss", "", 15)
		.await
		.unwrap();
	let named = store.watch_named("coastguard").await.unwrap().unwrap();
	let said = run_one(
		&named,
		&store,
		&search::Endpoints::live(),
		&Keys::default(),
		NOW,
	)
	.await
	.expect_err("refused")
	.to_string();
	assert!(
		said.starts_with("watch coastguard stayed silent:"),
		"{said}"
	);
	reset_for_tests();
}

#[tokio::test]
async fn a_page_run_says_what_changed_and_no_change_when_it_has_not() {
	let _turn = turn();
	let pages = Arc::new(std::sync::Mutex::new(Vec::from([
		"<html><head><title>Plans</title></head><body><main><p>A plan lists each \
		 discipline.</p></main></body></html>"
			.to_string(),
		"<html><head><title>Plans</title></head><body><main><p>A plan lists each \
		 discipline and its cost.</p></main></body></html>"
			.to_string(),
	])));
	let served = Arc::clone(&pages);
	let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
	let base = format!("http://{}", listener.local_addr().unwrap());
	std::thread::spawn(move || {
		// The first request shows the page as it was; the rest show it as it changed, which
		// is what the run after the change reads.
		for (count, stream) in listener.incoming().enumerate() {
			let Ok(mut stream) = stream else {
				break;
			};
			let mut buffer = [0; 2048];
			let _ = stream.read(&mut buffer);
			let body = served.lock().unwrap()[if count == 0 { 0 } else { 1 }].clone();
			let _ = write!(
				stream,
				"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
				body.len()
			);
		}
	});
	let url = format!("{base}/plan");
	let store = opened().await;
	store
		.add_watch("plans", WatchKind::Page, &url, "", 15)
		.await
		.unwrap();
	let named = store.watch_named("plans").await.unwrap().unwrap();
	let ran = run_one(
		&named,
		&store,
		&search::Endpoints::live(),
		&Keys::default(),
		NOW,
	)
	.await
	.unwrap_or_else(|error| panic!("{error}"));
	assert!(
		ran.text
			.contains("first run: the page as it is now is what later runs are compared with"),
		"{}",
		ran.text
	);
	assert!(ran.text.contains("kept as [S1]"), "{}", ran.text);

	// The page answers with its changed body from here on.
	{
		let mut held = pages.lock().unwrap();
		held[0] = held[1].clone();
	}
	let named = store.watch_named("plans").await.unwrap().unwrap();
	let ran = run_one(
		&named,
		&store,
		&search::Endpoints::live(),
		&Keys::default(),
		NOW + 60,
	)
	.await
	.unwrap_or_else(|error| panic!("{error}"));
	assert!(ran.text.contains(" · changed · asked "), "{}", ran.text);
	assert!(ran.text.contains("kept as [S2]"), "{}", ran.text);
	assert!(
		ran.text
			.contains("now: A plan lists each discipline and its cost."),
		"{}",
		ran.text
	);
	assert!(ran.noteworthy);

	// And with nothing changed again, no card.
	let named = store.watch_named("plans").await.unwrap().unwrap();
	let ran = run_one(
		&named,
		&store,
		&search::Endpoints::live(),
		&Keys::default(),
		NOW + 120,
	)
	.await
	.unwrap_or_else(|error| panic!("{error}"));
	assert!(
		ran.text
			.contains("no change from the run of 2026-12-06T02:04:00Z"),
		"{}",
		ran.text
	);
	assert!(!ran.noteworthy);
	reset_for_tests();
}

#[test]
fn the_volume_line_counts_by_the_day_and_says_what_is_undated() {
	let hits = vec![
		search::Hit {
			title: "a".into(),
			url: "https://a.test/1".into(),
			snippet: String::new(),
			date: "2026-12-04T10:00:00Z".into(),
		},
		search::Hit {
			title: "b".into(),
			url: "https://a.test/2".into(),
			snippet: String::new(),
			date: "2026-12-04T11:00:00Z".into(),
		},
		search::Hit {
			title: "c".into(),
			url: "https://a.test/3".into(),
			snippet: String::new(),
			date: "2026-12-05T09:30:00Z".into(),
		},
		search::Hit {
			title: "d".into(),
			url: "https://a.test/4".into(),
			snippet: String::new(),
			date: String::new(),
		},
	];
	assert_eq!(
		volume_line(&hits),
		"4 articles matched, 3 dated: 2026-12-04 ×2, 2026-12-05 ×1"
	);
	assert_eq!(volume_line(&[]), "0 articles matched, none of them dated");
}

#[test]
fn changed_lines_name_where_two_texts_part() {
	assert_eq!(
		changed_lines("one\ntwo\nthree", "one\ntwo\nthree"),
		vec!["the words moved without a line to point at"]
	);
	let changed = changed_lines("one\ntwo\nthree\nfour", "one\ntwo\nTHREE\nfour");
	assert_eq!(changed.len(), 2, "{changed:?}");
	assert!(changed[0].starts_with("was: three"), "{changed:?}");
	assert!(changed[1].starts_with("now: THREE"), "{changed:?}");
}

#[test]
fn the_due_arithmetic_runs_a_watch_when_its_interval_has_passed() {
	let never = feed_watch(1, "https://a.test/rss", "");
	assert!(is_due(&never, NOW), "a watch that never ran is due");
	assert_eq!(when_due(&never, NOW), "not run yet");
	let mut ran = feed_watch(1, "https://a.test/rss", "2026-12-06T02:00:00Z");
	assert!(!is_due(&ran, NOW), "three minutes of fifteen have passed");
	assert_eq!(when_due(&ran, NOW), "next run in 12 minutes");
	assert!(is_due(&ran, NOW + 12 * 60));
	assert_eq!(when_due(&ran, NOW + 12 * 60), "due now");
	// An interval of zero minutes from a hand-edited file is one, so a watch cannot spin.
	ran.interval_minutes = 0;
	assert_eq!(
		due_at(&ran, NOW),
		dates::unix("2026-12-06T02:00:00Z").unwrap() + 60
	);
}

#[tokio::test]
async fn what_a_watch_cannot_be_named_or_asked_is_said_before_anything_is_kept() {
	let _turn = turn();
	let store = opened().await;
	let mut bad_site = watch_args("add", "x", "gdelt", "drones");
	bad_site.site = Some("https://bad".to_string());
	let mut minutes = watch_args("add", "x", "feed", "https://a.test/rss");
	minutes.interval_minutes = Some(0);
	let mut asked = watch_args("add", "filtered", "gdelt", "drones");
	asked.ask = Some(true);
	for (args, wanted) in [
		(
			watch_args("add", "", "feed", "https://a.test/rss"),
			"a watch needs a name",
		),
		(
			watch_args("add", "x", "person", "someone"),
			"kind is feed, page, search or gdelt",
		),
		(
			watch_args("add", "x", "feed", "file:///etc/passwd"),
			"a feed watch needs an http address",
		),
		(
			watch_args("add", "x", "search", "   "),
			"a search watch needs words to ask",
		),
		(bad_site, "a site is a domain"),
		(minutes, "interval_minutes is 1..=1440, not 0"),
		(asked, "ask is left for a later step"),
	] {
		let said = add_in(&args, &store)
			.await
			.expect_err("refused")
			.to_string();
		assert!(said.contains(wanted), "{wanted:?} against {said}");
	}
	store
		.add_watch("taken", WatchKind::Feed, "https://a.test/rss", "", 15)
		.await
		.unwrap();
	assert!(
		add_in(
			&watch_args("add", "taken", "feed", "https://b.test/rss"),
			&store
		)
		.await
		.expect_err("refused")
		.to_string()
		.contains("a watch named \"taken\" is here already")
	);
	reset_for_tests();
}

#[tokio::test]
async fn a_watch_is_listed_removed_and_run_when_due() {
	let _turn = turn();
	let base = feed_site();
	let store = opened().await;
	let listed = list_text(&store, NOW).await.unwrap();
	assert!(
		listed.starts_with("watch: 0 kept · asked ")
			&& listed.ends_with("none is named here; watch add names one"),
		"{listed}"
	);
	store
		.add_watch(
			"coastguard",
			WatchKind::Feed,
			&format!("{base}/rss"),
			"",
			15,
		)
		.await
		.unwrap();
	let mut slow = watch_args("add", "slow", "feed", &format!("{base}/rss"));
	slow.interval_minutes = Some(60);
	add_in(&slow, &store).await.unwrap();

	let listed = list_text(&store, NOW).await.unwrap();
	assert!(
		listed.contains("1. coastguard · feed · every 15 minutes · not run yet · http"),
		"{listed}"
	);
	assert!(
		listed.contains("2. slow · feed · every 60 minutes"),
		"{listed}"
	);

	// Never-run watches are due: both run against the feed on this machine.
	let ran = run_due(&store, &search::Endpoints::live(), &Keys::default(), NOW).await;
	assert!(ran.text.contains("watch: 2 due · asked"), "{}", ran.text);
	assert!(ran.noteworthy);
	let ran = run_due(
		&store,
		&search::Endpoints::live(),
		&Keys::default(),
		NOW + 60,
	)
	.await;
	assert!(
		ran.text.contains("watch: nothing is due · asked"),
		"{}",
		ran.text
	);
	assert!(!ran.noteworthy);

	let removed = WatchArgs {
		action: "remove".to_string(),
		name: Some("coastguard".to_string()),
		..Default::default()
	};
	assert!(
		remove_in(&removed, &store)
			.await
			.unwrap()
			.contains("removed coastguard, with the items it saw")
	);
	assert!(
		remove_in(&removed, &store)
			.await
			.expect_err("gone")
			.to_string()
			.contains("no watch named coastguard is here")
	);
	reset_for_tests();
}

#[tokio::test]
async fn a_run_by_name_needs_the_watch_and_answers_its_items() {
	let _turn = turn();
	let base = feed_site();
	let store = opened().await;
	let said = run_named(
		&store,
		"missing",
		&search::Endpoints::live(),
		&Keys::default(),
		NOW,
	)
	.await
	.expect_err("no such watch")
	.to_string();
	assert!(
		said.contains("no watch named missing is here; watch list says which are"),
		"{said}"
	);
	store
		.add_watch(
			"coastguard",
			WatchKind::Feed,
			&format!("{base}/rss"),
			"",
			15,
		)
		.await
		.unwrap();
	let ran = run_named(
		&store,
		"coastguard",
		&search::Endpoints::live(),
		&Keys::default(),
		NOW,
	)
	.await
	.unwrap_or_else(|error| panic!("{error}"));
	assert!(
		ran.text.starts_with("watch: coastguard · feed · 2 new"),
		"{}",
		ran.text
	);
	reset_for_tests();
}

/// Live smoke, run by hand: `cargo test --locked -- --ignored live_watch_feed`. A feed is
/// read twice, and the second run says what is new since the first.
#[tokio::test]
#[ignore = "makes real network requests"]
async fn live_watch_feed() {
	let pool = sqlx::sqlite::SqlitePoolOptions::new()
		.max_connections(1)
		.connect("sqlite::memory:")
		.await
		.unwrap();
	crate::loop_v1::memory::MIGRATOR.run(&pool).await.unwrap();
	let store = Arc::new(Store::on(pool, "/work/app"));
	store
		.add_watch(
			"bbc",
			WatchKind::Feed,
			"https://feeds.bbci.co.uk/news/world/rss.xml",
			"",
			15,
		)
		.await
		.unwrap();
	let named = store.watch_named("bbc").await.unwrap().unwrap();
	let first = run_one(
		&named,
		&store,
		&search::Endpoints::live(),
		&crate::loop_v1::keys::keys(),
		unix_now(),
	)
	.await
	.map(|ran| ran.text)
	.unwrap_or_else(|error| format!("(not answered) {error}"));
	eprintln!("--- first run\n{first}");
	let named = store.watch_named("bbc").await.unwrap().unwrap();
	let second = run_one(
		&named,
		&store,
		&search::Endpoints::live(),
		&crate::loop_v1::keys::keys(),
		unix_now(),
	)
	.await
	.map(|ran| ran.text)
	.unwrap_or_else(|error| format!("(not answered) {error}"));
	eprintln!("--- second run\n{second}");
}
