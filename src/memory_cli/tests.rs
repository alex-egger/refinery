use sqlx::SqlitePool;

use super::*;
use refinery_base::TurnUsageSummary;
use refinery_memory::{Kind, NewSource, Origin, Scope, Unit, date_of, now};

fn app(pool: SqlitePool) -> Store {
	Store::on(pool, "/work/app")
}

/// The text with its runs of spaces folded, so a column's width is not part of the test.
fn flat(text: &str) -> String {
	text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[sqlx::test(migrations = "crates/memory/migrations")]
async fn stats_count_the_notes_and_the_runs(pool: SqlitePool) {
	let store = app(pool);
	let empty = stats_text(&store).await;
	assert!(
		empty.contains("notes for this workspace and everywhere: 0 notes\n\n"),
		"{empty}"
	);
	assert!(
		empty.contains("every run in this file: 0 sessions with model calls"),
		"{empty}"
	);
	assert!(!empty.contains("by model:"), "{empty}");

	for (kind, text) in [(Kind::Fact, "first"), (Kind::Decision, "second")] {
		store
			.remember(Scope::Workspace, kind, text, "test")
			.await
			.unwrap();
	}
	let session = store.session(Some(1)).await.unwrap();
	store
		.model_request(
			session,
			"root",
			"z-ai/glm-5.3",
			&TurnUsageSummary {
				input_tokens: Some(2_000),
				output_tokens: Some(400),
				turn_cost: Some(0.0123),
				..Default::default()
			},
			std::time::Duration::ZERO,
		)
		.await
		.unwrap();
	// The second call named no price, so the totals say how many they leave out.
	store
		.model_request(
			session,
			"root",
			"z-ai/glm-5.3",
			&TurnUsageSummary::default(),
			std::time::Duration::ZERO,
		)
		.await
		.unwrap();
	let text = flat(&stats_text(&store).await);
	assert!(text.contains("file: "), "{text}");
	assert!(
		text.contains("workspace: /work/app notes for this workspace and everywhere: 2 notes"),
		"{text}"
	);
	assert!(
		text.contains("2 notes decision 1 fact 1 every run"),
		"{text}"
	);
	assert!(
		text.contains(
			"1 session with model calls · 2 calls · 2,000 in · 400 out · $0.0123, and 1 call with no price",
		),
		"{text}"
	);
	assert!(
		text.contains(
			"0 tool calls, 0 refused by model: z-ai/glm-5.3 2 calls $0.0123, and 1 call with no price",
		),
		"{text}"
	);
}

#[sqlx::test(migrations = "crates/memory/migrations")]
async fn a_total_with_every_call_priced_prints_just_the_dollars(pool: SqlitePool) {
	let store = app(pool);
	let session = store.session(Some(1)).await.unwrap();
	store
		.model_request(
			session,
			"root",
			"z-ai/glm-5.3",
			&TurnUsageSummary {
				turn_cost: Some(0.0123),
				..Default::default()
			},
			std::time::Duration::ZERO,
		)
		.await
		.unwrap();
	let text = flat(&stats_text(&store).await);
	assert!(text.contains("$0.0123"), "{text}");
	assert!(
		!text.contains("with no price"),
		"a priced total says nothing about prices: {text}"
	);
}

#[sqlx::test(migrations = "crates/memory/migrations")]
async fn sources_are_listed_with_their_units_and_nothing_else(pool: SqlitePool) {
	let store = app(pool);
	assert_eq!(sources_text(&store, 5).await, "");
	store
		.put(&NewSource {
			url: "https://a.test/isr",
			final_url: "https://a.test/isr",
			origin: Origin::Web,
			published_at: "",
			path: "",
			title: "Collection plans",
			content_type: "text/html",
			sha256: "0000".to_string(),
			status: 200,
			bytes: 100,
			units: vec![
				Unit {
					label: "block 1".to_string(),
					text: "One.".to_string(),
				},
				Unit {
					label: "block 2".to_string(),
					text: "Two.".to_string(),
				},
			],
		})
		.await
		.unwrap();
	let today = date_of(&now()).unwrap().to_string();
	assert_eq!(
		sources_text(&store, 5).await,
		format!(
			"1 source kept, 1 shown\n [S1] Collection plans · https://a.test/isr · web · fetched {today} · 2 units\n"
		)
	);
}

#[sqlx::test(migrations = "crates/memory/migrations")]
async fn search_and_list_show_a_note_per_line(pool: SqlitePool) {
	let store = app(pool);
	assert_eq!(search_text(&store, "ledger").await, "");
	assert_eq!(list_text(&store, 5).await, "");
	store
		.remember(
			Scope::Global,
			Kind::HowTo,
			"the ledger is flushed nightly",
			"runbook",
		)
		.await
		.unwrap();
	store
		.remember(
			Scope::Global,
			Kind::Fact,
			"the cache is redis",
			"redis.conf",
		)
		.await
		.unwrap();
	let found = search_text(&store, "flushed").await;
	assert_eq!(found.lines().count(), 1, "{found}");
	assert!(
		found.starts_with("#1 [how_to · global] the ledger is flushed nightly (runbook, "),
		"{found}"
	);
	let listed = list_text(&store, 1).await;
	assert!(
		listed.starts_with("#2 [fact · global] the cache is redis"),
		"{listed}"
	);
}
