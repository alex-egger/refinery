use sqlx::SqlitePool;

use super::*;
use crate::{TAKEN, reset_for_tests};

fn app(pool: SqlitePool) -> Store {
	Store::on(pool, "/work/app")
}

fn note(text: &str, kind: &str, origin: &str) -> RememberArgs {
	RememberArgs {
		text: text.to_string(),
		kind: kind.to_string(),
		origin: origin.to_string(),
		scope: None,
		id: None,
	}
}

fn recall(query: &str, kind: Option<&str>) -> RecallArgs {
	RecallArgs {
		query: query.to_string(),
		limit: None,
		kind: kind.map(str::to_string),
	}
}

async fn says<T: std::fmt::Debug>(result: Result<T, ToolExecutionError>) -> String {
	match result {
		Ok(_) => panic!("the call was followed: {result:?}"),
		Err(error) => error.to_string(),
	}
}

#[sqlx::test]
async fn a_note_is_saved_then_recalled_with_its_number(pool: SqlitePool) {
	let store = app(pool);
	let found = recall_in(&recall("sqlite", None), &store).await.unwrap();
	assert_eq!(
		found,
		"recall: no note here has those words. Save what is worth keeping with `remember`.\n"
	);

	let saved = remember_in(
		&note("  the ledger is one SQLite file  ", "decision", "the user"),
		&store,
	)
	.await
	.unwrap();
	assert_eq!(saved, "remember: saved as #1 (decision · workspace)\n");
	let again = remember_in(
		&note("the ledger is one SQLite file", "fact", "a file"),
		&store,
	)
	.await
	.unwrap();
	assert_eq!(
		again, "remember: already saved as #1 (fact · workspace)\n",
		"the same words are one note, whichever kind the second call names"
	);

	let saved_on = store.recent(1).await.unwrap().remove(0).updated_at[..10].to_string();
	let found = recall_in(
		&RecallArgs {
			limit: Some(50),
			..recall("ledger file", Some("decision"))
		},
		&store,
	)
	.await
	.unwrap();
	assert_eq!(
		found,
		format!(
			"recall: 1 note(s), the best first. They may be stale: check before relying on them.\n\
				 #1 [decision · workspace] the ledger is one SQLite file (the user, {saved_on})\n"
		)
	);
	assert!(
		recall_in(&recall("ledger", Some("how_to")), &store)
			.await
			.unwrap()
			.starts_with("recall: no note")
	);
}

#[sqlx::test]
async fn a_note_is_changed_by_its_number_and_never_made_twice(pool: SqlitePool) {
	let store = app(pool);
	remember_in(
		&note("deploys go out on fridays", "decision", "standup"),
		&store,
	)
	.await
	.unwrap();
	remember_in(
		&note(
			"releases are tagged by the release script",
			"how-to",
			"RELEASING.md",
		),
		&store,
	)
	.await
	.unwrap();
	let mut change = note("deploys go out on tuesdays", "decision", "standup");
	change.id = Some(1);
	assert_eq!(
		remember_in(&change, &store).await.unwrap(),
		"remember: changed #1 (decision · workspace)\ndeploys go out on tuesdays\n"
	);
	assert_eq!(
		store.recent(5).await.unwrap().len(),
		2,
		"changed, not added"
	);

	change.id = Some(99);
	assert_eq!(
		says(remember_in(&change, &store).await).await,
		"there is no note #99 here to change"
	);
	let mut clash = note("deploys go out on tuesdays", "decision", "standup");
	clash.id = Some(2);
	assert!(
		says(remember_in(&clash, &store).await)
			.await
			.contains("another note of this scope says exactly that")
	);
}

#[sqlx::test]
async fn a_call_that_cannot_be_followed_says_what_is_missing(pool: SqlitePool) {
	let store = app(pool);
	assert!(
		says(recall_in(&recall("   ", None), &store).await)
			.await
			.contains("recall needs the `query`")
	);
	assert!(
		says(recall_in(&recall("ledger", Some("thought")), &store).await)
			.await
			.contains("`thought` is not a kind of note")
	);

	for (args, wanted) in [
		(note("  ", "fact", "the user"), "remember needs the `text`"),
		(
			note("x".repeat(MAX_NOTE_CHARS + 1).as_str(), "fact", "the user"),
			"at most 2000 characters",
		),
		(
			note("a note", "guess", "the user"),
			"`guess` is not a kind of note",
		),
		(note("a note", "fact", "  "), "remember needs the `origin`"),
	] {
		assert!(
			says(remember_in(&args, &store).await)
				.await
				.contains(wanted),
			"{wanted}"
		);
	}
	let mut away = note("a note", "fact", "the user");
	away.scope = Some("everywhere".to_string());
	assert!(
		says(remember_in(&away, &store).await)
			.await
			.contains("`everywhere` is not a scope")
	);

	// A note for every workspace reads as one.
	away.scope = Some(" Global ".to_string());
	assert_eq!(
		remember_in(&away, &store).await.unwrap(),
		"remember: saved as #1 (fact · global)\n"
	);
	assert_eq!(store.recent(5).await.unwrap()[0].scope, Scope::Global);
}

#[tokio::test]
async fn with_no_open_file_there_is_nothing_to_recall_and_the_reason_says_so() {
	let _turn = TAKEN.lock().unwrap_or_else(|error| error.into_inner());
	reset_for_tests();
	assert!(open_store().is_none());
	assert_eq!(closed_reason(), "the memory file is not open in this run");
	reset_for_tests();
}
