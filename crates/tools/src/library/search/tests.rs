use super::super::add::add_in;
use super::super::tests::{Scratch, add, in_workspace, kept_store, write};
use super::*;
use refinery_memory::TAKEN;

#[tokio::test]
#[allow(
	clippy::await_holding_lock,
	reason = "serializes test access to the one installed file"
)]
async fn the_library_is_searched_by_words_and_by_folder() {
	let _turn = TAKEN.lock().unwrap_or_else(|error| error.into_inner());
	let scratch = Scratch::new("search");
	write(
		&scratch,
		"docs/budget.md",
		"The budget requests twelve hulls.".repeat(20).as_bytes(),
	);
	write(
		&scratch,
		"tables/hulls.md",
		"A hull is a ship's body. The budget says so too."
			.repeat(20)
			.as_bytes(),
	);
	let store = kept_store().await;
	in_workspace(&scratch, async {
			let store = store.as_ref();
			add_in(&add("docs/budget.md"), store).await.unwrap();
			add_in(&add("tables/hulls.md"), store).await.unwrap();
			let search = |query: &str, under: Option<&str>| LibrarySearchArgs {
				query: query.to_string(),
				path_prefix: under.map(str::to_string),
				limit: None,
			};
			let found = search_in(&search("hulls budget", None), store).await.unwrap();
			assert!(found.starts_with("library_search: 2 source(s), the best first."), "{found}");
			assert!(found.contains(" [S1] budget · docs/budget.md · library · fetched "), "{found}");
			assert!(found.contains(" [S2] hulls · tables/hulls.md · library · fetched "), "{found}");
			let found = search_in(&search("hulls", Some("tables")), store).await.unwrap();
			assert!(found.contains("1 source(s)") && found.contains("[S2] hulls · tables/hulls.md"), "{found}");
			let said = search_in(&search("zamboni", None), store).await.unwrap();
			assert_eq!(
				said,
				"library_search: nothing in the library has those words. library_add keeps a file of the workspace.\n"
			);
			let said = search_in(&search("zamboni", Some("docs/")), store).await.unwrap();
			assert!(said.contains("nothing in the library has those words under docs/."), "{said}");
			let said = match search_in(&search("hulls", Some("../")), store).await {
				Ok(found) => panic!("the call was followed: {found}"),
				Err(error) => error.to_string(),
			};
			assert!(said.contains("a path prefix is a folder in the workspace"), "{said}");
		})
		.await;
	refinery_memory::reset_for_tests();
}
