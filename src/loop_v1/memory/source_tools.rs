//! `source_search` and `source_open`: the model's side of the sources, what the tools fetched.

use rig::tool::{Tool, ToolContext, ToolExecutionError};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{Store, closed_reason, date_of, open_store, sources::pattern};

/// The most sources one search returns.
const MOST_FOUND: usize = 8;
/// The most one open returns unless told more.
const READ: usize = 24_000;
/// The most one open returns.
const READ_CEILING: usize = 60_000;

#[derive(Debug, Clone, Deserialize)]
pub struct SourceSearchArgs {
	/// Words a stored page should contain.
	pub query: String,
	/// The most sources to return: five unless asked, never more than eight.
	#[serde(default)]
	pub limit: Option<usize>,
}

pub struct SourceSearch;

impl Tool for SourceSearch {
	const NAME: &'static str = "source_search";
	type Error = ToolExecutionError;
	type Args = SourceSearchArgs;
	type Output = String;

	fn description(&self) -> String {
		"Search what the tools fetched and stored: pages, PDFs by page, feed items, library files. Each answer names a source by its number, to read with source_open and cite as [S12]."
			.to_string()
	}

	fn parameters(&self) -> Value {
		json!({"type":"object","required":["query"],"properties":{
			"query":{"type":"string","description":"The words a stored page should contain"},
			"limit":{"type":"integer","description":"The most sources to return; 5 unless asked, 8 at most"}
		}})
	}

	async fn call(
		&self,
		_ctx: &mut ToolContext,
		args: Self::Args,
	) -> Result<String, Self::Error> {
		let store = open_store().ok_or_else(|| ToolExecutionError::other(closed_reason()))?;
		source_search_in(&args, &store).await
	}
}

/// The tool's answer for one store, so a test can give its own.
pub(crate) async fn source_search_in(
	args: &SourceSearchArgs,
	store: &Store,
) -> Result<String, ToolExecutionError> {
	let query = args.query.trim();
	if query.is_empty() {
		return Err(ToolExecutionError::other(
			"source_search needs the `query`: the words a stored page should contain",
		));
	}
	let Some(words) = pattern(query) else {
		return Err(ToolExecutionError::other(
			"none of those words can be searched on: say what the page is about",
		));
	};
	let limit = args.limit.unwrap_or(5).clamp(1, MOST_FOUND);
	let hits = store
		.find_sources(&words, None, None, limit, None)
		.await
		.map_err(|error| {
			ToolExecutionError::other(format!("the sources could not be searched: {error}"))
		})?;
	if hits.is_empty() {
		return Ok(
			"source_search: nothing stored has those words. web_fetch stores what it fetches.\n"
				.to_string(),
		);
	}
	let mut out = format!(
		"source_search: {} source(s), the best first. Read one with source_open; cite it as its number.\n",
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

#[derive(Debug, Clone, Deserialize)]
pub struct SourceOpenArgs {
	/// A source's number, as [S12] names it.
	pub id: i64,
	/// A unit of it by its number, as a search named it.
	#[serde(default)]
	pub unit: Option<i64>,
	/// Words: the unit that matches them best is read instead.
	#[serde(default)]
	pub query: Option<String>,
	/// The most characters to return: 24000 unless asked, 60000 at most.
	#[serde(default)]
	pub max_chars: Option<usize>,
}

pub struct SourceOpen;

impl Tool for SourceOpen {
	const NAME: &'static str = "source_open";
	type Error = ToolExecutionError;
	type Args = SourceOpenArgs;
	type Output = String;

	fn description(&self) -> String {
		"Read a stored source by its number: one unit of it, the unit that matches words, or the first. Cite what it says as [S12]."
			.to_string()
	}

	fn parameters(&self) -> Value {
		json!({"type":"object","required":["id"],"properties":{
			"id":{"type":"integer","description":"A source's number, as [S12] names it"},
			"unit":{"type":"integer","description":"A unit of it by its number, as a search named it"},
			"query":{"type":"string","description":"Words: the unit that matches them best is read instead"},
			"max_chars":{"type":"integer","description":"The most characters to return (default 24000, max 60000)"}
		}})
	}

	async fn call(
		&self,
		_ctx: &mut ToolContext,
		args: Self::Args,
	) -> Result<String, Self::Error> {
		let store = open_store().ok_or_else(|| ToolExecutionError::other(closed_reason()))?;
		source_open_in(&args, &store).await
	}
}

/// The tool's answer for one store, so a test can give its own.
pub(crate) async fn source_open_in(
	args: &SourceOpenArgs,
	store: &Store,
) -> Result<String, ToolExecutionError> {
	let max_chars = args.max_chars.unwrap_or(READ).clamp(1, READ_CEILING);
	let stored = store.by_id(args.id).await.map_err(|error| {
		ToolExecutionError::other(format!("the source could not be read: {error}"))
	})?;
	let Some(stored) = stored else {
		return Err(ToolExecutionError::other(format!(
			"[S{}] is not a stored source: source_search finds the ones that are",
			args.id
		)));
	};
	let source = &stored.source;
	let count = stored.units.len();
	let (named, page) = if let Some(unit) = args.unit {
		let Some(at) = stored.units.iter().position(|page| page.unit == unit) else {
			return Err(ToolExecutionError::other(format!(
				"[S{}] has {count} unit(s): ask for one numbered 1 to {count}",
				args.id
			)));
		};
		(
			format!("{} of {count}", stored.units[at].label),
			&stored.units[at],
		)
	} else if let Some(query) = args
		.query
		.as_deref()
		.map(str::trim)
		.filter(|q| !q.is_empty())
	{
		let Some(words) = pattern(query) else {
			return Err(ToolExecutionError::other(
				"none of those words can be searched on: say what to look for",
			));
		};
		let found = store.best(args.id, &words).await.map_err(|error| {
			ToolExecutionError::other(format!("the source could not be searched: {error}"))
		})?;
		let at = found
			.as_ref()
			.and_then(|page| stored.units.iter().position(|unit| unit.unit == page.unit))
			.unwrap_or(0);
		let named = if found.is_some() {
			format!(
				"the best of {count} for those words: {}",
				stored.units[at].label
			)
		} else {
			format!(
				"nothing in it matches those words; here is {} of {count}",
				stored.units[at].label
			)
		};
		(named, &stored.units[at])
	} else {
		(
			format!("{} of {count}", stored.units[0].label),
			&stored.units[0],
		)
	};
	let (text, truncated) = cut(&page.text, max_chars);
	let published = date_of(&source.published_at)
		.map(|date| format!(" · published {date}"))
		.unwrap_or_default();
	let mut out = format!(
		"source_open: [S{}] · {} · {} · fetched {}{} · {named}\n{text}\n",
		source.id,
		source.origin.name(),
		source.final_url,
		source.fetched_at,
		published
	);
	if truncated {
		out.push_str(
			"\n[...truncated; raise max_chars to 60000, or read the part that matters with `query`]\n",
		);
	}
	if args.unit.is_none() && args.query.is_none() && count > 1 {
		out.push_str(&format!(
			"units: {}. Ask for one with `unit`.\n",
			labels(&stored.units)
		));
	}
	Ok(out)
}

/// What units a source has, as one line: `page 1 to page 312`, or the names when they differ.
fn labels(units: &[super::sources::Page]) -> String {
	let words: Vec<(&str, i64)> = units.iter().map(|unit| named(&unit.label)).collect();
	let (first_word, first) = words[0];
	if first == 1
		&& words
			.iter()
			.enumerate()
			.all(|(at, (word, number))| *word == first_word && *number == at as i64 + 1)
	{
		let (_, last) = words[words.len() - 1];
		return format!("{first_word} 1 to {first_word} {last}");
	}
	units
		.iter()
		.map(|unit| unit.label.as_str())
		.collect::<Vec<_>>()
		.join(", ")
}

/// `page 3` into its word and its number, when it is written that way.
fn named(label: &str) -> (&str, i64) {
	match label.split_once(' ') {
		Some((word, number)) => (word, number.parse().unwrap_or(0)),
		None => (label, 0),
	}
}

fn cut(text: &str, max: usize) -> (&str, bool) {
	if text.chars().count() <= max {
		return (text, false);
	}
	let end = text
		.char_indices()
		.nth(max)
		.map_or(text.len(), |(at, _)| at);
	(&text[..end], true)
}

#[cfg(test)]
mod tests {
	use sqlx::SqlitePool;

	use super::*;
	use crate::loop_v1::memory::{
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
}
