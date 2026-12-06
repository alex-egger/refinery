//! `library_search`: the sources kept from the workspace, found by their words.

use rig::tool::{Tool, ToolContext, ToolExecutionError};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::loop_v1::memory::{Origin, Store, closed_reason, open_store, pattern};

#[derive(Debug, Clone, Deserialize)]
pub struct LibrarySearchArgs {
	/// Words a kept document should contain.
	pub query: String,
	/// Only files under this folder in the workspace, such as `docs/`.
	#[serde(default)]
	pub path_prefix: Option<String>,
	/// The most sources to return: 5 unless asked, 8 at most.
	#[serde(default)]
	pub limit: Option<usize>,
}

pub struct LibrarySearch;

impl Tool for LibrarySearch {
	const NAME: &'static str = "library_search";
	type Error = ToolExecutionError;
	type Args = LibrarySearchArgs;
	type Output = String;

	fn description(&self) -> String {
		"Search the documents kept from the workspace, by their words: each answer names a source by its number, with the page, slide or sheet that matched. Read one with source_open; cite it as its number."
			.to_string()
	}

	fn parameters(&self) -> Value {
		json!({"type":"object","required":["query"],"properties":{
			"query":{"type":"string","description":"The words a kept document should contain"},
			"path_prefix":{"type":"string","description":"Only files under this folder, such as docs/"},
			"limit":{"type":"integer","description":"The most sources to return; 5 unless asked, 8 at most"}
		}})
	}

	async fn call(
		&self,
		_ctx: &mut ToolContext,
		args: Self::Args,
	) -> Result<String, Self::Error> {
		let store = open_store().ok_or_else(|| ToolExecutionError::other(closed_reason()))?;
		search_in(&args, &store).await
	}
}

/// The most sources one search returns.
const MOST_FOUND: usize = 8;

/// The tool's answer for one store, so a test can give its own.
pub(crate) async fn search_in(
	args: &LibrarySearchArgs,
	store: &Store,
) -> Result<String, ToolExecutionError> {
	let query = args.query.trim();
	if query.is_empty() {
		return Err(ToolExecutionError::other(
			"library_search needs the `query`: the words a kept document should contain",
		));
	}
	let Some(words) = pattern(query) else {
		return Err(ToolExecutionError::other(
			"none of those words can be searched on: say what the document is about",
		));
	};
	let under = args
		.path_prefix
		.as_deref()
		.map(str::trim)
		.filter(|prefix| !prefix.is_empty());
	if under.is_some_and(|prefix| prefix.contains("..") || prefix.starts_with(['/', '\\'])) {
		return Err(ToolExecutionError::other(
			"a path prefix is a folder in the workspace, such as docs/",
		));
	}
	// A folder is matched as a folder: `docs` does not take `docs-old`.
	let under = under.map(|prefix| {
		let prefix = prefix.replace('\\', "/");
		if prefix.ends_with('/') {
			prefix
		} else {
			format!("{prefix}/")
		}
	});
	let limit = args.limit.unwrap_or(5).clamp(1, MOST_FOUND);
	let hits = store
		.find_sources(&words, None, under.as_deref(), limit, Some(Origin::Library))
		.await
		.map_err(|error| {
			ToolExecutionError::other(format!("the library could not be searched: {error}"))
		})?;
	if hits.is_empty() {
		return Ok(format!(
			"library_search: nothing in the library has those words{under}. library_add keeps a file of the workspace.\n",
			under = under.map_or(String::new(), |prefix| format!(" under {prefix}"))
		));
	}
	let mut out = format!(
		"library_search: {} source(s), the best first. Read one with source_open; cite it as its number.\n",
		hits.len()
	);
	for hit in &hits {
		out.push_str(&format!(
			" {} · unit {} ({})\n   {}\n",
			hit.source.line(),
			hit.unit,
			hit.label,
			hit.excerpt
		));
	}
	Ok(out)
}

#[cfg(test)]
mod tests {
	use super::super::add::add_in;
	use super::super::tests::{Scratch, add, in_workspace, kept_store, write};
	use super::*;
	use crate::loop_v1::memory::TAKEN;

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
		crate::loop_v1::memory::reset_for_tests();
	}
}
