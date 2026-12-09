//! `library_search`: the sources kept from the workspace, found by their words.

use refinery_base::tool_impl;
use rig::tool::ToolExecutionError;
use serde::Deserialize;
use serde_json::json;

use refinery_memory::{Origin, Store, closed_reason, open_store, pattern};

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

tool_impl! {
	LibrarySearch {
		name: "library_search",
		args: LibrarySearchArgs,
		description: "Search the documents kept from the workspace, by their words: each answer names a source by its number, with the page, slide or sheet that matched. Read one with source_open; cite it as its number.",
		parameters: json!({"type":"object","required":["query"],"properties":{
					"query":{"type":"string","description":"The words a kept document should contain"},
					"path_prefix":{"type":"string","description":"Only files under this folder, such as docs/"},
					"limit":{"type":"integer","description":"The most sources to return; 5 unless asked, 8 at most"}
				}}),
		call: args => {
			let store = open_store().ok_or_else(|| ToolExecutionError::other(closed_reason()))?;
					search_in(&args, &store).await
		},
	}
}

/// The most sources one search returns.
const MOST_FOUND: usize = 8;

/// The tool's answer for one store, so a test can give its own.
pub async fn search_in(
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
mod tests;
