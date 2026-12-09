use sqlx::SqlitePool;

use super::*;
use crate::{
	Origin, now,
	sources::{NewSource, Page, Unit},
};

fn app(pool: SqlitePool) -> Store {
	Store::on(pool, "/work/app")
}

async fn keep(store: &Store, units: Vec<(&str, &str)>) -> i64 {
	store
		.put(&NewSource {
			url: "https://a.test/isr",
			final_url: "https://a.test/isr",
			origin: Origin::Web,
			published_at: "2026-11-30T09:00:00Z",
			path: "",
			title: "Collection plans",
			content_type: "text/html",
			sha256: "0000".to_string(),
			status: 200,
			bytes: 100,
			units: units
				.into_iter()
				.map(|(label, text)| Unit {
					label: label.to_string(),
					text: text.to_string(),
				})
				.collect(),
		})
		.await
		.unwrap()
}

fn open(id: i64) -> SourceOpenArgs {
	SourceOpenArgs {
		id,
		unit: None,
		query: None,
		max_chars: None,
	}
}

async fn says<T: std::fmt::Debug>(result: Result<T, ToolExecutionError>) -> String {
	match result {
		Ok(_) => panic!("the call was followed: {result:?}"),
		Err(error) => error.to_string(),
	}
}

#[sqlx::test]
async fn a_source_is_found_by_its_words_and_read_by_its_number(pool: SqlitePool) {
	let store = app(pool);
	let search = SourceSearchArgs {
		query: "indicator changes".to_string(),
		limit: None,
	};
	assert_eq!(
		source_search_in(&search, &store).await.unwrap(),
		"source_search: nothing stored has those words. web_fetch stores what it fetches.\n"
	);
	let id = keep(
		&store,
		vec![
			(
				"block 1",
				"A collection plan lists each discipline against the target.",
			),
			("block 2", "An indicator is watched until it changes."),
		],
	)
	.await;

	let today = date_of(&now()).unwrap().to_string();
	assert_eq!(
		source_search_in(&search, &store).await.unwrap(),
		format!(
			"source_search: 1 source(s), the best first. Read one with source_open; cite it as its number.\n \
				 [S{id}] Collection plans · https://a.test/isr · web · fetched {today} · unit 2 (block 2)\n   \
				 An indicator is watched until it changes.\n"
		)
	);

	let read = source_open_in(&open(id), &store).await.unwrap();
	let head = format!("source_open: [S{id}] · web · https://a.test/isr · fetched ");
	assert!(read.starts_with(&head), "{read}");
	assert!(
		read.contains(" · published 2026-11-30 · block 1 of 2\n"),
		"{read}"
	);
	assert!(
		read.ends_with("units: block 1 to block 2. Ask for one with `unit`.\n"),
		"{read}"
	);

	let mut second = open(id);
	second.unit = Some(2);
	assert!(
		source_open_in(&second, &store)
			.await
			.unwrap()
			.ends_with("block 2 of 2\nAn indicator is watched until it changes.\n")
	);
	second.unit = Some(9);
	assert!(
		says(source_open_in(&second, &store).await)
			.await
			.contains("[S1] has 2 unit(s)")
	);

	let mut by_words = open(id);
	by_words.query = Some("indicator".to_string());
	assert!(
		source_open_in(&by_words, &store)
			.await
			.unwrap()
			.contains("the best of 2 for those words: block 2\nAn indicator")
	);
	by_words.query = Some("zamboni".to_string());
	assert!(
		source_open_in(&by_words, &store)
			.await
			.unwrap()
			.contains("nothing in it matches those words; here is block 1 of 2\n")
	);

	let mut short = open(id);
	short.max_chars = Some(10);
	assert!(
		source_open_in(&short, &store)
			.await
			.unwrap()
			.contains("\nA collecti\n\n[...truncated")
	);
}

#[sqlx::test]
async fn a_call_that_cannot_be_followed_says_what_is_missing(pool: SqlitePool) {
	let store = app(pool);
	assert!(
		says(source_open_in(&open(4), &store).await)
			.await
			.contains("[S4] is not a stored source")
	);
	for (query, wanted) in [
		("   ", "source_search needs the `query`"),
		("the and of", "none of those words can be searched on"),
	] {
		assert!(
			says(
				source_search_in(
					&SourceSearchArgs {
						query: query.to_string(),
						limit: None,
					},
					&store
				)
				.await
			)
			.await
			.contains(wanted)
		);
	}
}

#[test]
fn pages_are_named_by_a_range_when_they_run_in_order() {
	let pages = |labels: &[&str]| {
		labels
			.iter()
			.enumerate()
			.map(|(at, label)| Page {
				unit: at as i64 + 1,
				label: label.to_string(),
				text: String::new(),
			})
			.collect::<Vec<_>>()
	};
	assert_eq!(
		labels(&pages(&["page 1", "page 2", "page 3"])),
		"page 1 to page 3"
	);
	assert_eq!(
		labels(&pages(&["block 1", "sheet 2", "item 3"])),
		"block 1, sheet 2, item 3"
	);
	assert_eq!(labels(&pages(&["whole"])), "whole");
}
