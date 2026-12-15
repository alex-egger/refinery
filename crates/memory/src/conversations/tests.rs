use sqlx::SqlitePool;

use super::*;

fn app(pool: SqlitePool) -> Store {
	Store::on(pool, "/work/app")
}

/// What a tab writes: `turns` prompts, and the history that holds them.
fn written(revision: i64, turns: i64, messages: &str) -> Written<'_> {
	Written {
		revision,
		title: "why the gate is red",
		mode: "build",
		turns,
		tokens: 1_024,
		cost_usd: 0.0125,
		messages,
	}
}

#[sqlx::test]
async fn a_conversation_is_kept_once_and_read_back_as_it_was_written(pool: SqlitePool) {
	let store = app(pool);
	let id = store
		.keep_conversation(None, written(1, 1, r#"[{"role":"user"}]"#))
		.await
		.unwrap()
		.unwrap();
	let read = store.conversation(id).await.unwrap().unwrap();
	assert_eq!(read.id, id);
	assert_eq!(read.revision, 1);
	assert_eq!(read.title, "why the gate is red");
	assert_eq!(read.mode, "build");
	assert_eq!(read.turns, 1);
	assert_eq!(read.tokens, 1_024);
	assert_eq!(read.cost_usd, 0.0125);
	assert_eq!(read.messages, r#"[{"role":"user"}]"#);
	// A first write makes the row, so when it was made and changed last are the same.
	assert!(!read.created_at.is_empty());
	assert_eq!(read.created_at, read.updated_at);
}

#[sqlx::test]
async fn a_later_write_takes_and_one_older_than_what_is_there_is_refused(pool: SqlitePool) {
	let store = app(pool);
	let id = store
		.keep_conversation(None, written(1, 1, "one"))
		.await
		.unwrap()
		.unwrap();
	assert_eq!(
		store
			.keep_conversation(Some(id), written(2, 2, "one and two"))
			.await
			.unwrap(),
		Some(id)
	);
	let read = store.conversation(id).await.unwrap().unwrap();
	assert_eq!((read.revision, read.turns), (2, 2));
	assert_eq!(read.messages, "one and two");

	// A write older than what is there leaves the row alone, and takes nothing from it.
	assert_eq!(
		store
			.keep_conversation(Some(id), written(1, 1, "stale"))
			.await
			.unwrap(),
		None
	);
	let read = store.conversation(id).await.unwrap().unwrap();
	assert_eq!(read.revision, 2);
	assert_eq!(read.messages, "one and two");
	// A newer one still takes.
	assert_eq!(
		store
			.keep_conversation(Some(id), written(3, 3, "three"))
			.await
			.unwrap(),
		Some(id)
	);
}

#[sqlx::test]
async fn a_conversation_belongs_to_the_workspace_that_saved_it(pool: SqlitePool) {
	let here = Store::on(pool.clone(), "/work/here");
	let there = Store::on(pool, "/work/there");
	let id = here
		.keep_conversation(None, written(1, 1, "here"))
		.await
		.unwrap()
		.unwrap();
	assert!(there.conversation(id).await.unwrap().is_none());
	assert!(there.conversations(10).await.unwrap().is_empty());
	assert_eq!(
		there
			.keep_conversation(Some(id), written(2, 2, "there"))
			.await
			.unwrap(),
		None
	);
	assert_eq!(
		here.conversation(id).await.unwrap().unwrap().messages,
		"here"
	);

	let listed = here.conversations(10).await.unwrap();
	assert_eq!(listed.len(), 1);
	assert_eq!((listed[0].id, listed[0].turns), (id, 1));
	assert_eq!(listed[0].title, "why the gate is red");
	assert_eq!(listed[0].mode, "build");
	assert_eq!(listed[0].cost_usd, 0.0125);
	assert!(!listed[0].updated_at.is_empty());
}

#[sqlx::test]
async fn a_forgotten_conversation_is_gone_and_no_write_brings_it_back(pool: SqlitePool) {
	let store = app(pool);
	let id = store
		.keep_conversation(None, written(1, 1, "kept"))
		.await
		.unwrap()
		.unwrap();
	assert!(store.forget_conversation(id).await.unwrap());
	assert!(!store.forget_conversation(id).await.unwrap());
	assert!(store.conversation(id).await.unwrap().is_none());
	assert_eq!(
		store
			.keep_conversation(Some(id), written(2, 2, "again"))
			.await
			.unwrap(),
		None
	);
	assert!(store.conversation(id).await.unwrap().is_none());
}

#[sqlx::test]
async fn only_the_newest_are_kept(pool: SqlitePool) {
	let store = app(pool);
	let mut ids = Vec::new();
	for turns in 1..=6 {
		ids.push(
			store
				.keep_conversation(None, written(1, turns, "history"))
				.await
				.unwrap()
				.unwrap(),
		);
	}
	assert_eq!(store.trim_conversations(4).await.unwrap(), 2);
	let kept: Vec<i64> = store
		.conversations(10)
		.await
		.unwrap()
		.into_iter()
		.map(|listed| listed.id)
		.collect();
	assert_eq!(kept, [ids[5], ids[4], ids[3], ids[2]]);
	assert_eq!(store.trim_conversations(4).await.unwrap(), 0);
}
