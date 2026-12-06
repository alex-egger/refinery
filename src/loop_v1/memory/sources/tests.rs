//! Tests for the stored pages.

use sqlx::SqlitePool;

use super::*;

fn app(pool: SqlitePool) -> Store {
	Store::on(pool, "/work/app")
}

fn page<'a>(url: &'a str, title: &'a str, units: &'a [(&'a str, &'a str)]) -> NewSource<'a> {
	NewSource {
		url,
		final_url: url,
		origin: Origin::Web,
		published_at: "",
		path: "",
		title,
		content_type: "text/html",
		sha256: "0000".to_string(),
		status: 200,
		bytes: 1_000,
		units: units
			.iter()
			.map(|(label, text)| Unit {
				label: label.to_string(),
				text: text.to_string(),
			})
			.collect(),
	}
}

#[sqlx::test]
async fn a_source_is_kept_in_units_found_by_words_and_read_again(pool: SqlitePool) {
	let store = app(pool);
	assert_eq!(store.count().await.unwrap(), 0);
	assert!(
		store
			.latest("https://a.test/isr", Duration::from_secs(60))
			.await
			.unwrap()
			.is_none()
	);

	let first = store
		.put(&page(
			"https://a.test/isr",
			"Collection plans",
			&[
				(
					"block 1",
					"A collection plan lists each discipline against the target.",
				),
				("block 2", "An indicator is watched until it changes."),
			],
		))
		.await
		.unwrap();
	assert_eq!(first, 1);
	let second = store
		.put(&page(
			"https://a.test/budget",
			"Budget",
			&[(
				"block 1",
				"The budget requests twelve hulls in the shipbuilding account.",
			)],
		))
		.await
		.unwrap();
	assert_eq!(second, 2);
	assert_eq!(store.count().await.unwrap(), 2);

	let stored = store
		.latest("https://a.test/isr", Duration::from_secs(60))
		.await
		.unwrap()
		.unwrap();
	assert_eq!(stored.source.units, 2);
	assert_eq!(
		stored.units[1].text,
		"An indicator is watched until it changes."
	);
	let today = date_of(&now()).unwrap().to_string();
	assert_eq!(
		stored.source.line(),
		format!("[S1] Collection plans · https://a.test/isr · web · fetched {today}")
	);
	assert!(store.by_id(99).await.unwrap().is_none());

	// A source is listed once, by its best unit.
	let hits = store
		.find_sources(&pattern("hulls budget").unwrap(), None, None, 5, None)
		.await
		.unwrap();
	assert_eq!(hits.len(), 1);
	assert_eq!(hits[0].source.id, second);
	assert_eq!(hits[0].label, "block 1");
	assert!(hits[0].excerpt.contains("hulls"), "{}", hits[0].excerpt);
	assert_eq!(
		store
			.find_sources(&pattern("indicator plan").unwrap(), None, None, 5, None)
			.await
			.unwrap()
			.len(),
		1
	);
	// Within one source, the unit that matches.
	let hits = store
		.find_sources(&pattern("indicator").unwrap(), Some(first), None, 5, None)
		.await
		.unwrap();
	assert_eq!((hits[0].source.id, hits[0].unit), (first, 2));
	assert!(
		store
			.find_sources(&pattern("hulls").unwrap(), Some(first), None, 5, None)
			.await
			.unwrap()
			.is_empty()
	);
	assert_eq!(
		store
			.best(first, &pattern("indicator").unwrap())
			.await
			.unwrap()
			.map(|p| p.unit),
		Some(2)
	);
	// A library file is found by its words, and only under its folder when asked.
	let book = store
		.put(&NewSource {
			path: "docs/budget.pdf",
			origin: Origin::Library,
			..page(
				"file://docs/budget.pdf",
				"Budget book",
				&[("page 1", "Twelve hulls are requested.")],
			)
		})
		.await
		.unwrap();
	assert_eq!(
		store
			.find_sources(&pattern("hulls").unwrap(), None, Some("docs/"), 5, None)
			.await
			.unwrap()
			.len(),
		1
	);
	assert!(
		store
			.find_sources(&pattern("hulls").unwrap(), None, Some("nope/"), 5, None)
			.await
			.unwrap()
			.is_empty()
	);
	// The library alone, when asked.
	let found = store
		.find_sources(
			&pattern("hulls").unwrap(),
			None,
			None,
			5,
			Some(Origin::Library),
		)
		.await
		.unwrap();
	assert_eq!(found.len(), 1);
	assert_eq!(
		(found[0].source.id, found[0].label.as_str()),
		(book, "page 1")
	);
	assert!(
		store
			.find_sources(
				&pattern("indicator").unwrap(),
				None,
				None,
				5,
				Some(Origin::Library)
			)
			.await
			.unwrap()
			.is_empty()
	);
	// A library file is found again by its path and the digest of its bytes.
	let again = store
		.library_file("docs/budget.pdf", "0000")
		.await
		.unwrap()
		.unwrap();
	assert_eq!(
		(again.id, again.units, again.origin),
		(book, 1, Origin::Library)
	);
	assert!(
		store
			.library_file("docs/budget.pdf", "1111")
			.await
			.unwrap()
			.is_none()
	);
	assert_eq!(
		store
			.recent_sources(2)
			.await
			.unwrap()
			.iter()
			.map(|source| source.id)
			.collect::<Vec<_>>(),
		vec![book, second]
	);

	// A copy older than asked for is not served.
	sqlx::query("UPDATE sources SET fetched_at = '2020-01-01T00:00:00Z'")
		.execute(&store.pool)
		.await
		.unwrap();
	assert!(
		store
			.latest("https://a.test/isr", Duration::from_secs(3_600))
			.await
			.unwrap()
			.is_none()
	);
}

#[sqlx::test]
async fn past_five_hundred_files_the_oldest_library_file_goes(pool: SqlitePool) {
	let store = app(pool);
	fn file(path: &str) -> NewSource<'_> {
		NewSource {
			path,
			origin: Origin::Library,
			..page("", "", &[("whole", "A file of the library.")])
		}
	}
	let paths: Vec<String> = (0..=LIBRARY_FILES)
		.map(|n| format!("docs/file{n}.txt"))
		.collect();
	let mut kept = Vec::new();
	for path in &paths[..LIBRARY_FILES as usize] {
		kept.push(store.put(&file(path)).await.unwrap());
	}
	let web = store
		.put(&page(
			"https://a.test/one",
			"One",
			&[("block 1", "A page of the web.")],
		))
		.await
		.unwrap();
	// Full, and nothing is removed.
	assert_eq!(store.library_count().await.unwrap(), LIBRARY_FILES);
	store.make_room().await.unwrap();
	assert_eq!(store.count().await.unwrap() as i64, LIBRARY_FILES + 1);

	// The next file makes room for itself: the library's oldest, and no page of the web.
	store
		.put(&file(&paths[LIBRARY_FILES as usize]))
		.await
		.unwrap();
	assert_eq!(store.library_count().await.unwrap(), LIBRARY_FILES);
	assert!(store.by_id(kept[0]).await.unwrap().is_none());
	assert!(store.by_id(kept[1]).await.unwrap().is_some());
	assert!(store.by_id(web).await.unwrap().is_some());
}

#[test]
fn a_page_is_cut_into_blocks_where_a_paragraph_ends() {
	let paragraph = "word ".repeat(90) + "\n\n";
	let text = paragraph.repeat(100);
	let units = blocks(&text);
	assert!(units.len() > 1, "{} blocks", units.len());
	for unit in &units {
		assert!(unit.text.chars().count() <= 4_500 + 500, "{}", unit.label);
		assert!(!unit.text.ends_with("\n\n"));
	}
	assert_eq!(units[0].label, "block 1");
	assert_eq!(
		units.last().unwrap().label,
		format!("block {}", units.len())
	);
	// Every character of the page is in a block.
	let joined = units
		.iter()
		.map(|unit| unit.text.as_str())
		.collect::<Vec<_>>()
		.join(" ");
	assert_eq!(
		joined.split_whitespace().count(),
		text.split_whitespace().count()
	);

	let one = blocks("Short page.\n\nOne paragraph.");
	assert_eq!(one.len(), 1);
	assert_eq!(one[0].text, "Short page.\n\nOne paragraph.");
	assert!(blocks("").len() == 1);
}

#[test]
fn a_search_takes_each_word_as_a_phrase() {
	assert_eq!(
		pattern("hulls AND \"budget\"").unwrap(),
		"\"hulls\" OR \"budget\""
	);
	assert_eq!(pattern("the and of"), None);
	assert_eq!(escape_like("a_b%c"), "a\\_b\\%c");
}

#[sqlx::test]
async fn a_daily_allowance_is_counted_by_its_day_and_its_source(pool: SqlitePool) {
	let store = Store::on(pool, "/work/app");
	assert_eq!(store.spent("sam_gov").await.unwrap(), 0);
	for _ in 0..8 {
		store.spend("sam_gov", 1).await.unwrap();
	}
	store.spend("another", 3).await.unwrap();
	assert_eq!(store.spent("sam_gov").await.unwrap(), 8);
	assert_eq!(store.spent("another").await.unwrap(), 3);
	// Another day is another count.
	sqlx::query!(
		r#"INSERT INTO api_calls (day, source, calls) VALUES ('1999-01-01', 'sam_gov', 5)"#
	)
	.execute(&store.pool)
	.await
	.unwrap();
	assert_eq!(store.spent("sam_gov").await.unwrap(), 8);
	assert_eq!(today().len(), 10);
}
