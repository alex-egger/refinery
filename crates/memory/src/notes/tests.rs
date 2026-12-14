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

/// A file's permission bits, on unix.
#[cfg(unix)]
fn mode_of(path: &std::path::Path) -> u32 {
	use std::os::unix::fs::PermissionsExt;
	std::fs::metadata(path)
		.expect("the file is there")
		.permissions()
		.mode()
		& 0o777
}

/// The conversations are plain text, so the file and everything beside it is the user's alone:
/// the directory is read by nobody else, and neither is the database or its write-ahead log.
/// A store an older build left at the default modes is brought in line on the open.
#[cfg(unix)]
#[tokio::test]
async fn the_store_and_everything_beside_it_are_readable_by_its_owner_alone() {
	let dir = std::env::temp_dir().join(format!(
		"refinery-memory-modes-{}-{}",
		std::process::id(),
		std::time::SystemTime::now()
			.duration_since(std::time::UNIX_EPOCH)
			.expect("the clock")
			.as_nanos()
	));
	let _ = std::fs::remove_dir_all(&dir);
	let file = dir.join("deep").join("memory.db");
	// A store an older build made: the file is there at the default mode before the open.
	std::fs::create_dir_all(file.parent().expect("a parent")).unwrap();
	std::fs::File::create(&file).unwrap();

	let store = Store::open(&file, "/work/app").await.expect("made");
	let made = file.parent().expect("a parent").to_path_buf();
	assert_eq!(mode_of(&made), 0o700, "the directory is the user's alone");
	assert_eq!(mode_of(&file), 0o600, "the database is the user's alone");
	assert_eq!(
		mode_of(&made.join("memory.db-wal")),
		0o600,
		"the write-ahead log holds the prompts and replies"
	);
	assert_eq!(
		mode_of(&made.join("memory.db-shm")),
		0o600,
		"the shared-memory file travels with the log"
	);
	drop(store);
	let _ = std::fs::remove_dir_all(&dir);
}
