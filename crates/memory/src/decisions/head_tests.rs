use sqlx::SqlitePool;

use super::*;

fn app(pool: SqlitePool) -> Store {
	Store::on(pool, "/work/app")
}

#[sqlx::test]
async fn an_unasked_question_is_nowhere_and_a_slug_is_taken_once(pool: SqlitePool) {
	let store = app(pool);
	assert!(store.decide_latest().await.unwrap().is_none());
	assert!(
		store
			.decision_by_question("build or buy?")
			.await
			.unwrap()
			.is_none()
	);
	assert!(!store.decision_slug_taken("build-or-buy").await.unwrap());
	let id = store
		.decide_open(
			"build or buy?",
			"build-or-buy",
			&["build".into(), "buy".into()],
		)
		.await
		.unwrap();
	assert_eq!(store.decide_latest().await.unwrap(), Some(id));
	assert!(
		store
			.decision_by_question(" build or buy? ")
			.await
			.unwrap()
			.is_none(),
		"the question is matched as it was kept, not as it was trimmed"
	);
	assert!(store.decision_slug_taken("build-or-buy").await.unwrap());
}
