use std::time::Duration;

use sqlx::SqlitePool;

use super::*;
use crate::{Origin, sources::NewSource};

fn app(pool: SqlitePool) -> Store {
	Store::on(pool, "/work/app")
}

async fn keep(store: &Store, name: &str, text: &str) -> i64 {
	store
		.put(&NewSource {
			url: &format!("https://a.test/{name}"),
			final_url: &format!("https://a.test/{name}"),
			origin: Origin::Web,
			published_at: "",
			path: "",
			title: name,
			content_type: "text/html",
			sha256: "0000".to_string(),
			status: 200,
			bytes: 100,
			units: vec![super::super::sources::Unit {
				label: "block 1".to_string(),
				text: text.to_string(),
			}],
		})
		.await
		.unwrap()
}

#[sqlx::test]
async fn a_report_passes_when_its_citations_exist_and_its_quotations_are_in_them(
	pool: SqlitePool,
) {
	let store = app(pool);
	let one = keep(
		&store,
		"budget",
		"The budget requests twelve hulls — the shipbuilding one, in the account. Total: $8.1B.",
	)
	.await;
	let two = keep(
		&store,
		"crs",
		"Russia has deployed additional air-defence batteries to Kaliningrad.",
	)
	.await;

	let clean = format!(
		"## Findings\n\nThe Navy wants twelve hulls [S{one}]. CRS wrote that “Russia has deployed additional air-defence batteries” [S{two}].\n\n```\n[S99] \"nothing in code is read\"\n```\n"
	);
	let found = check(&store, &clean).await;
	assert!(found.is_clean(), "{:#?}", found.lines());
	assert_eq!(
		(found.citations, found.sources, found.quotations),
		(2, 2, 1)
	);
	assert!(found.uncited.is_empty(), "{:?}", found.uncited);

	let third = keep(&store, "uncited", "Nobody cites this one.").await;
	let broken = format!(
		"The account “requests **twelve** hulls — the `shipbuilding` one” [S{one}].\n\n\
			 A line with a quote and no citation: \"Russia has deployed additional ground batteries\".\n\n\
			 The wrong source: “Russia has deployed additional batteries” [S{one}].\n\n\
			 Invented: “the budget buys twenty hulls” [S{two}].\n\n\
			 Dangling: something [S99], and again [S99].\n\n\
			 > nothing at all in blockquote form [S{one}]\n"
	);
	let found = check(&store, &broken).await;
	assert!(!found.is_clean());
	assert_eq!(found.dangling, vec![(9, 99)]);
	assert_eq!(found.sources, 2);
	assert_eq!(found.unverified.len(), 4, "{:#?}", found.unverified);
	// Quotation marks, emphasis and a dash did not get in the way of the first line.
	assert!(
		found.unverified.iter().all(|lost| lost.line != 1),
		"{:#?}",
		found.unverified
	);
	// With no citation where it stands, a quotation is looked for in every source the report cites.
	assert_eq!(found.unverified[0].line, 3);
	assert!(found.unverified[0].here.is_empty());
	assert_eq!(found.unverified[0].tried.len(), 3);
	assert_eq!(found.unverified[1].line, 5);
	assert_eq!(found.unverified[1].here, vec![one]);
	assert!(found.unverified[2].missing.contains("twenty"));
	assert_eq!(found.unverified[3].line, 11, "the blockquote");

	// The source fetched within the day and cited nowhere is named; the cited ones are not.
	let named: Vec<i64> = found.uncited.iter().map(|source| source.id).collect();
	assert_eq!(named, vec![third], "newest first");
	let shown = found.lines().join("\n");
	assert!(shown.contains("[S99] is not a stored source"), "{shown}");
	assert!(shown.contains("cited nowhere here: 1"), "{shown}");
	assert!(
		shown.contains("is in none of the report's sources"),
		"{shown}"
	);
	assert!(
		shown.contains(&format!("[S{third}] uncited · https://a.test/uncited")),
		"{shown}"
	);

	// A short phrase in quotation marks is not a passage, and an ellipsis leaves words out.
	let fine = format!(
		"It is a \"program of record\" and no more [S{one}]. The budget “requests twelve hulls ... in the account.” [S{one}]\n"
	);
	let found = check(&store, &fine).await;
	assert!(found.is_clean(), "{:#?}", found.lines());
	assert_eq!(found.quotations, 1);
}

#[test]
fn text_is_compared_in_one_case_one_mark_and_single_spaces() {
	assert_eq!(
		fold("  The “Twelve” **hulls**\n— `now` "),
		"the \"twelve\" hulls - now"
	);
	assert_eq!(
		pieces("requests twelve hulls [...] in the account."),
		vec!["requests twelve hulls", "in the account."]
	);
	assert_eq!(pieces("twelve ... x"), vec!["twelve"]);
	assert_eq!(numbers("S12, S14; 15"), vec![12, 14, 15]);
	assert_eq!(cut("abcdefgh", 4), "abcd…");
	assert_eq!(cut("abcd", 8), "abcd");
}

#[sqlx::test]
async fn a_source_fetched_long_ago_is_not_listed_as_uncited(pool: SqlitePool) {
	let store = app(pool);
	let id = keep(&store, "old", "Long ago.").await;
	sqlx::query("UPDATE sources SET fetched_at = '2020-01-01T00:00:00Z' WHERE id = ?")
		.bind(id)
		.execute(&store.pool)
		.await
		.unwrap();
	assert!(
		store
			.latest("https://a.test/old", Duration::from_secs(86_400))
			.await
			.unwrap()
			.is_none()
	);
	let found = check(&store, "No citations here.").await;
	assert!(found.uncited.is_empty(), "{:?}", found.uncited);
}
