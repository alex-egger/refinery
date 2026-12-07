//! Tests for the decide tool: the weighing, the layout, and the six actions, each answered
//! straight from a store of its own. Nothing here reaches the installed store.

use std::sync::Arc;

use sqlx::SqlitePool;

use super::*;
use crate::loop_v1::memory::{Criterion, Decision, KeptScore, Store};

fn app(pool: SqlitePool) -> Arc<Store> {
	Arc::new(Store::on(pool, "/work/app"))
}

fn args(action: &str) -> DecideArgs {
	DecideArgs {
		action: action.to_string(),
		..Default::default()
	}
}

fn says<T: std::fmt::Debug>(result: Result<T, ToolExecutionError>) -> String {
	match result {
		Ok(found) => panic!("the call was followed: {found:?}"),
		Err(error) => error.to_string(),
	}
}

/// Open the decision the show quotes, through the tool's own path: three options, two
/// criteria, five of the six pairs scored — one pair left for the `·` — a risk, and a
/// decision point with its watch. Answers with the decision's number.
async fn three_options(store: &Arc<Store>) -> i64 {
	let opened = decide_in(
		&DecideArgs {
			action: "open".to_string(),
			question: Some(
				"How should the fixture be kept in step with the format?".to_string(),
			),
			options: Some(vec![
				"build it".to_string(),
				"buy one".to_string(),
				"wait it out".to_string(),
			]),
			..Default::default()
		},
		Some(Arc::clone(store)),
	)
	.await
	.unwrap_or_else(|error| panic!("{error}"));
	let id = opened
		.split("decision #")
		.nth(1)
		.and_then(|rest| rest.split(' ').next())
		.and_then(|number| number.parse::<i64>().ok())
		.unwrap_or_else(|| panic!("no number in {opened}"));
	for (name, weight) in [("cost", 3.0), ("fit", 1.0)] {
		decide_in(
			&DecideArgs {
				action: "criterion".to_string(),
				name: Some(name.to_string()),
				weight: Some(weight),
				decision: Some(id),
				..Default::default()
			},
			Some(Arc::clone(store)),
		)
		.await
		.unwrap_or_else(|error| panic!("{error}"));
	}
	for (option, criterion, score, reason) in [
		("build it", "cost", 4, "half a day, and it stays ours"),
		("build it", "fit", 4, "we know the odd corners"),
		("buy one", "cost", 3, "a licence a seat, paid once"),
		("wait it out", "cost", 5, "nothing spent today"),
		("wait it out", "fit", 1, "the work stays in people's heads"),
	] {
		decide_in(
			&DecideArgs {
				action: "score".to_string(),
				option: Some(option.to_string()),
				criterion: Some(criterion.to_string()),
				score: Some(score),
				reason: Some(reason.to_string()),
				decision: Some(id),
				..Default::default()
			},
			Some(Arc::clone(store)),
		)
		.await
		.unwrap_or_else(|error| panic!("{error}"));
	}
	decide_in(
		&DecideArgs {
			action: "risk".to_string(),
			text: Some(
				"the bought fixture drifts from the format without our knowing".to_string(),
			),
			likelihood: Some("medium".to_string()),
			impact: Some("a silent wrong answer".to_string()),
			mitigation: Some("one replay a week against a kept sample".to_string()),
			decision: Some(id),
			..Default::default()
		},
		Some(Arc::clone(store)),
	)
	.await
	.unwrap_or_else(|error| panic!("{error}"));
	decide_in(
		&DecideArgs {
			action: "decision_point".to_string(),
			trigger: Some("the sample set passes a thousand files".to_string()),
			options: Some(vec!["reopen with the vendor".to_string()]),
			watch: Some(true),
			decision: Some(id),
			..Default::default()
		},
		Some(Arc::clone(store)),
	)
	.await
	.unwrap_or_else(|error| panic!("{error}"));
	id
}

#[sqlx::test(migrations = "crates/memory/migrations")]
async fn a_question_already_kept_is_not_opened_twice(pool: SqlitePool) {
	let store = app(pool);
	let first = decide_in(
		&DecideArgs {
			action: "open".to_string(),
			question: Some("build or buy?".to_string()),
			options: Some(vec!["build".to_string(), "buy".to_string()]),
			..Default::default()
		},
		Some(Arc::clone(&store)),
	)
	.await
	.unwrap_or_else(|error| panic!("{error}"));
	assert!(first.contains("decision #1 opened"), "{first}");
	let again = decide_in(
		&DecideArgs {
			action: "open".to_string(),
			question: Some(" build or buy? ".to_string()),
			options: Some(vec!["rent".to_string(), "borrow".to_string()]),
			..Default::default()
		},
		Some(Arc::clone(&store)),
	)
	.await
	.unwrap_or_else(|error| panic!("{error}"));
	assert!(again.contains("already here as decision #1"), "{again}");
	assert!(
		!again.contains("rent"),
		"the new options are not taken: {again}"
	);
}

#[sqlx::test(migrations = "crates/memory/migrations")]
async fn a_criterion_holds_the_share_of_the_whole_its_weight_makes(pool: SqlitePool) {
	let store = app(pool);
	decide_in(
		&DecideArgs {
			action: "open".to_string(),
			question: Some("build or buy?".to_string()),
			options: Some(vec!["build".to_string(), "buy".to_string()]),
			..Default::default()
		},
		Some(Arc::clone(&store)),
	)
	.await
	.unwrap_or_else(|error| panic!("{error}"));
	let cost = decide_in(
		&DecideArgs {
			action: "criterion".to_string(),
			name: Some("cost".to_string()),
			weight: Some(3.0),
			..Default::default()
		},
		Some(Arc::clone(&store)),
	)
	.await
	.unwrap_or_else(|error| panic!("{error}"));
	assert!(
		cost.contains("holds 100% of the whole (3.00 of 3.00)"),
		"{cost}"
	);
	let fit = decide_in(
		&DecideArgs {
			action: "criterion".to_string(),
			name: Some("fit".to_string()),
			weight: Some(1.0),
			..Default::default()
		},
		Some(Arc::clone(&store)),
	)
	.await
	.unwrap_or_else(|error| panic!("{error}"));
	assert!(
		fit.contains("holds 25% of the whole (1.00 of 4.00)"),
		"{fit}"
	);
	let refused = says(
		decide_in(
			&DecideArgs {
				action: "criterion".to_string(),
				name: Some("speed".to_string()),
				weight: Some(0.0),
				..Default::default()
			},
			Some(Arc::clone(&store)),
		)
		.await,
	);
	assert!(
		refused.contains("weight is a positive number, not 0"),
		"{refused}"
	);
}

#[sqlx::test(migrations = "crates/memory/migrations")]
async fn a_score_is_refused_without_a_reason_and_off_the_held_names(pool: SqlitePool) {
	let store = app(pool);
	decide_in(
		&DecideArgs {
			action: "open".to_string(),
			question: Some("build or buy?".to_string()),
			options: Some(vec!["build".to_string(), "buy".to_string()]),
			..Default::default()
		},
		Some(Arc::clone(&store)),
	)
	.await
	.unwrap_or_else(|error| panic!("{error}"));
	decide_in(
		&DecideArgs {
			action: "criterion".to_string(),
			name: Some("cost".to_string()),
			weight: Some(1.0),
			..Default::default()
		},
		Some(Arc::clone(&store)),
	)
	.await
	.unwrap_or_else(|error| panic!("{error}"));
	let no_reason = says(
		decide_in(
			&DecideArgs {
				action: "score".to_string(),
				option: Some("build".to_string()),
				criterion: Some("cost".to_string()),
				score: Some(4),
				..Default::default()
			},
			Some(Arc::clone(&store)),
		)
		.await,
	);
	assert!(
		no_reason.contains("score needs the `reason`"),
		"a score is never taken without one: {no_reason}"
	);
	let no_option = says(
		decide_in(
			&DecideArgs {
				action: "score".to_string(),
				option: Some("rent".to_string()),
				criterion: Some("cost".to_string()),
				score: Some(4),
				reason: Some("cheap".to_string()),
				..Default::default()
			},
			Some(Arc::clone(&store)),
		)
		.await,
	);
	assert!(
		no_option.contains("holds no option \"rent\""),
		"the option is refused by name: {no_option}"
	);
	let no_criterion = says(
		decide_in(
			&DecideArgs {
				action: "score".to_string(),
				option: Some("build".to_string()),
				criterion: Some("speed".to_string()),
				score: Some(4),
				reason: Some("fast".to_string()),
				..Default::default()
			},
			Some(Arc::clone(&store)),
		)
		.await,
	);
	assert!(
		no_criterion.contains("holds no criterion \"speed\""),
		"the criterion is refused by name: {no_criterion}"
	);
	let out_of_range = says(
		decide_in(
			&DecideArgs {
				action: "score".to_string(),
				option: Some("build".to_string()),
				criterion: Some("cost".to_string()),
				score: Some(6),
				reason: Some("very cheap".to_string()),
				..Default::default()
			},
			Some(Arc::clone(&store)),
		)
		.await,
	);
	assert!(
		out_of_range.contains("score is 1 to 5, not 6"),
		"{out_of_range}"
	);
}

#[sqlx::test(migrations = "crates/memory/migrations")]
async fn scoring_the_same_pair_again_replaces_the_score_and_says_so(pool: SqlitePool) {
	let store = app(pool);
	decide_in(
		&DecideArgs {
			action: "open".to_string(),
			question: Some("build or buy?".to_string()),
			options: Some(vec!["build".to_string(), "buy".to_string()]),
			..Default::default()
		},
		Some(Arc::clone(&store)),
	)
	.await
	.unwrap_or_else(|error| panic!("{error}"));
	decide_in(
		&DecideArgs {
			action: "criterion".to_string(),
			name: Some("cost".to_string()),
			weight: Some(1.0),
			..Default::default()
		},
		Some(Arc::clone(&store)),
	)
	.await
	.unwrap_or_else(|error| panic!("{error}"));
	let score = DecideArgs {
		action: "score".to_string(),
		option: Some("build".to_string()),
		criterion: Some("cost".to_string()),
		score: Some(4),
		reason: Some("half a day".to_string()),
		..Default::default()
	};
	let first = decide_in(&score, Some(Arc::clone(&store)))
		.await
		.unwrap_or_else(|error| panic!("{error}"));
	assert!(!first.contains("replaces"), "{first}");
	let again = decide_in(
		&DecideArgs {
			score: Some(2),
			reason: Some("the harness needs it first".to_string()),
			..score
		},
		Some(Arc::clone(&store)),
	)
	.await
	.unwrap_or_else(|error| panic!("{error}"));
	assert!(
		again.contains("replaces the 4 that was there"),
		"the replacement is said: {again}"
	);
}

#[sqlx::test(migrations = "crates/memory/migrations")]
async fn a_decision_point_becomes_a_search_watch_named_for_the_decision(pool: SqlitePool) {
	let store = app(pool);
	decide_in(
		&DecideArgs {
			action: "open".to_string(),
			question: Some("build or buy?".to_string()),
			options: Some(vec!["build".to_string(), "buy".to_string()]),
			..Default::default()
		},
		Some(Arc::clone(&store)),
	)
	.await
	.unwrap_or_else(|error| panic!("{error}"));
	let without = decide_in(
		&DecideArgs {
			action: "decision_point".to_string(),
			trigger: Some("a second vendor ships".to_string()),
			options: Some(vec!["buy".to_string()]),
			..Default::default()
		},
		Some(Arc::clone(&store)),
	)
	.await
	.unwrap_or_else(|error| panic!("{error}"));
	assert!(without.contains("no watch"), "{without}");
	let with = decide_in(
		&DecideArgs {
			action: "decision_point".to_string(),
			trigger: Some("the bought fixture drifts from the format".to_string()),
			options: Some(vec!["reopen with the vendor".to_string()]),
			watch: Some(true),
			..Default::default()
		},
		Some(Arc::clone(&store)),
	)
	.await
	.unwrap_or_else(|error| panic!("{error}"));
	assert!(
		with.contains(
			"it became the watch decide-build-or-buy, a search run every 15 minutes"
		),
		"{with}"
	);
	let named = store
		.watch_named("decide-build-or-buy")
		.await
		.unwrap()
		.unwrap();
	assert_eq!(named.kind, crate::loop_v1::memory::WatchKind::Search);
	assert_eq!(named.target, "the bought fixture drifts from the format");
}

#[sqlx::test]
async fn a_closed_store_is_answered_with_one_sentence() {
	let refused = says(decide_in(&args("show"), None).await);
	assert!(
		refused.contains("decide weighs its decisions in the memory file, and none is open"),
		"{refused}"
	);
}

#[sqlx::test(migrations = "crates/memory/migrations")]
async fn an_action_the_tool_does_not_hold_is_refused(pool: SqlitePool) {
	let store = app(pool);
	let refused = says(decide_in(&args("reopen"), Some(Arc::clone(&store))).await);
	assert!(
		refused.contains(
			"action is open, criterion, score, risk, decision_point or show, not \"reopen\""
		),
		"{refused}"
	);
}

/// A row of the show's matrix, split by its spaces: the option's words, then one cell a
/// criterion.
fn row(shown: &str, name: &str) -> Vec<String> {
	shown
		.lines()
		.find(|line| line.starts_with(name))
		.unwrap_or_else(|| panic!("the row for {name} is drawn:\n{shown}"))
		.split_whitespace()
		.map(str::to_string)
		.collect()
}

#[sqlx::test(migrations = "crates/memory/migrations")]
async fn the_show_of_a_three_option_decision_quotes_its_totals_its_matrix_and_its_register(
	pool: SqlitePool,
) {
	let store = app(pool);
	let id = three_options(&store).await;
	let shown = decide_in(
		&DecideArgs {
			action: "show".to_string(),
			decision: Some(id),
			..Default::default()
		},
		Some(Arc::clone(&store)),
	)
	.await
	.unwrap_or_else(|error| panic!("{error}"));
	// Cost weighs three quarters, fit one quarter. `build it` and `wait it out` tie on 4.00
	// and are separated by their names; `buy one` scored cost alone, so its total is that
	// alone — 2.25 — with its unscored pair a `·` in the matrix and never a zero.
	assert!(
		shown.contains("weighted totals, the highest first"),
		"{shown}"
	);
	assert!(shown.contains("1. build it 4.00 of 5.00"), "{shown}");
	assert!(shown.contains("2. wait it out 4.00 of 5.00"), "{shown}");
	assert!(shown.contains("3. buy one 2.25 of 5.00"), "{shown}");
	assert!(
		shown.contains("a pair nobody scored is left out, never a zero"),
		"{shown}"
	);
	assert!(shown.contains("cost 75%"), "{shown}");
	assert!(shown.contains("fit 25%"), "{shown}");
	assert_eq!(
		row(&shown, "build it"),
		vec!["build", "it", "4", "4"],
		"{shown}"
	);
	assert_eq!(
		row(&shown, "wait it out"),
		vec!["wait", "it", "out", "5", "1"],
		"{shown}"
	);
	assert_eq!(
		row(&shown, "buy one"),
		vec!["buy", "one", "3", "·"],
		"{shown}"
	);
	assert!(
		shown.contains("the scores, each with its reason:")
			&& shown.contains("build it × cost 4 · \"half a day, and it stays ours\""),
		"{shown}"
	);
	assert!(
		shown.contains("the register:") && shown.contains("likelihood medium"),
		"{shown}"
	);
	assert!(
		shown.contains("the points:") && shown.contains("watch decide-"),
		"{shown}"
	);
	assert!(
		shown.ends_with(
			"a score is an argument written down with its reason, and not a measurement.\n"
		),
		"{shown}"
	);
}

#[test]
fn the_weighing_leaves_an_unscored_pair_out_instead_of_reading_it_as_a_zero() {
	let decision = Decision {
		id: 1,
		slug: "one".to_string(),
		question: "one?".to_string(),
		opened_at: "2026-12-06T02:03:00Z".to_string(),
		options: vec!["a".to_string(), "b".to_string()],
		criteria: vec![
			Criterion {
				name: "cost".to_string(),
				weight: 3.0,
			},
			Criterion {
				name: "fit".to_string(),
				weight: 1.0,
			},
		],
		scores: vec![
			KeptScore {
				option: "a".to_string(),
				criterion: "cost".to_string(),
				score: 4,
				reason: String::new(),
			},
			KeptScore {
				option: "b".to_string(),
				criterion: "cost".to_string(),
				score: 2,
				reason: String::new(),
			},
			KeptScore {
				option: "b".to_string(),
				criterion: "fit".to_string(),
				score: 4,
				reason: String::new(),
			},
		],
		risks: Vec::new(),
		points: Vec::new(),
	};
	let weighed = weighing(&decision);
	// `a` scored only cost: its total is 3.00, and the unscored pair on fit is left out —
	// not read as 0, which would hand `b` a win it was never given.
	assert_eq!(
		weighed.ranked,
		vec![("a".to_string(), 3.0), ("b".to_string(), 2.5)]
	);
	assert!(weighed.unscored.is_empty(), "both options have a score");
	assert_eq!(
		weighed.cells[0],
		("a".to_string(), vec!["4".to_string(), "·".to_string()])
	);
}
