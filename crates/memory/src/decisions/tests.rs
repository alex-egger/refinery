//! Tests for the decisions' store methods: opening, the weighing, the register and the whole
//! read. Every test runs on its own pool, so none of them reaches the installed store.

use sqlx::SqlitePool;

use super::Store;

fn app(pool: SqlitePool) -> Store {
	Store::on(pool, "/work/app")
}

/// A decision with two options, kept through the store's own path, and its number.
async fn opened(pool: SqlitePool) -> (Store, i64) {
	let store = app(pool);
	let id = store
		.decide_open(
			"build the fixture or buy one?",
			"build-or-buy",
			&["build it".to_string(), "buy one".to_string()],
		)
		.await
		.unwrap();
	(store, id)
}

#[sqlx::test]
async fn a_decision_is_read_whole_with_its_options_in_order(pool: SqlitePool) {
	let (store, id) = opened(pool).await;
	let kept = store.decide_decision(id).await.unwrap().unwrap();
	assert_eq!(kept.slug, "build-or-buy");
	assert_eq!(kept.question, "build the fixture or buy one?");
	assert!(!kept.opened_at.is_empty());
	assert_eq!(kept.options, vec!["build it", "buy one"]);
	assert!(kept.criteria.is_empty() && kept.scores.is_empty() && kept.risks.is_empty());
	assert!(store.decide_decision(99).await.unwrap().is_none());
}

#[sqlx::test]
async fn a_criterion_keeps_its_weight_and_replaces_it_when_named_again(pool: SqlitePool) {
	let (store, id) = opened(pool).await;
	store.decide_criterion(id, "cost", 2.0).await.unwrap();
	store.decide_criterion(id, "risk", 1.0).await.unwrap();
	store.decide_criterion(id, "cost", 3.0).await.unwrap();
	let kept = store.decide_decision(id).await.unwrap().unwrap();
	assert_eq!(kept.criteria.len(), 2, "a criterion is not kept twice");
	assert_eq!(kept.criteria[0].name, "cost");
	assert_eq!(kept.criteria[0].weight, 3.0);
	assert_eq!(kept.criteria[1].weight, 1.0);
}

#[sqlx::test]
async fn a_score_is_kept_a_pair_at_a_time_and_replaced_with_its_reason(pool: SqlitePool) {
	let (store, id) = opened(pool).await;
	store.decide_criterion(id, "cost", 1.0).await.unwrap();
	assert!(
		store
			.decide_score(id, "build it", "cost", 4, "half a day of work")
			.await
			.unwrap()
	);
	// The same pair again writes over the score and the reason: a row is kept either way,
	// and the tool says the replacement from the score it read before.
	assert!(
		store
			.decide_score(id, "build it", "cost", 2, "the harness needs it first")
			.await
			.unwrap()
	);
	// An option or a criterion the decision does not hold is no pair at all.
	assert!(
		!store
			.decide_score(id, "borrow one", "cost", 3, "not an option here")
			.await
			.unwrap()
	);
	assert!(
		!store
			.decide_score(id, "build it", "speed", 3, "no such criterion")
			.await
			.unwrap()
	);
	let kept = store.decide_decision(id).await.unwrap().unwrap();
	assert_eq!(kept.scores.len(), 1);
	assert_eq!(kept.scores[0].score, 2);
	assert_eq!(kept.scores[0].reason, "the harness needs it first");
}

#[sqlx::test]
async fn the_register_and_the_points_are_kept_with_their_watch(pool: SqlitePool) {
	let (store, id) = opened(pool).await;
	store
		.decide_add_risk(
			id,
			"the fixture drifts from the real format",
			"medium",
			"a silent wrong answer",
			"one replay a week against a kept sample",
		)
		.await
		.unwrap();
	store
		.decide_add_point(
			id,
			"the sample set passes 1,000 files",
			&[
				"keep building".to_string(),
				"reopen with the vendor".to_string(),
			],
			"decide-build-or-buy",
		)
		.await
		.unwrap();
	store
		.decide_add_point(id, "a second vendor ships", &["buy one".to_string()], "")
		.await
		.unwrap();
	let kept = store.decide_decision(id).await.unwrap().unwrap();
	assert_eq!(kept.risks.len(), 1);
	assert_eq!(kept.risks[0].likelihood, "medium");
	assert_eq!(
		kept.risks[0].mitigation,
		"one replay a week against a kept sample"
	);
	assert_eq!(kept.points.len(), 2);
	assert_eq!(
		kept.points[0].options,
		vec!["keep building", "reopen with the vendor"]
	);
	assert_eq!(kept.points[0].watch, "decide-build-or-buy");
	assert_eq!(
		kept.points[1].watch, "",
		"a point without a query became no watch"
	);
}
