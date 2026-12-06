//! arXiv's API, an Atom feed of papers. Each word of the query is looked for in every field.

use rig::tool::ToolExecutionError;
use url::Url;

use super::{Endpoints, Hit};
use crate::loop_v1::tools::{dates, http, xml};
/// arXiv's API, an Atom feed of papers. Each word of the query is looked for in every field.
pub(super) async fn arxiv(
	query: &str,
	limit: usize,
	endpoints: &Endpoints,
) -> Result<Vec<Hit>, ToolExecutionError> {
	let search: Vec<String> = query
		.split_whitespace()
		.take(12)
		.map(|word| {
			if word.chars().all(|c| c.is_alphanumeric()) {
				format!("all:{word}")
			} else {
				format!("all:\"{word}\"")
			}
		})
		.collect();
	let mut url = Url::parse(&endpoints.arxiv)
		.map_err(|e| ToolExecutionError::other(format!("invalid address: {e}")))?;
	url.query_pairs_mut()
		.append_pair("search_query", &search.join(" AND "))
		.append_pair("start", "0")
		.append_pair("max_results", &limit.to_string())
		.append_pair("sortBy", "relevance");
	let answer = http::get(
		&url,
		"application/atom+xml, application/xml;q=0.9, */*;q=0.5",
		&[],
	)
	.await?;
	if !answer.ok() {
		return Err(http::refused(&answer));
	}
	arxiv_entries(&String::from_utf8_lossy(&answer.body), limit)
}

pub(super) fn arxiv_entries(feed: &str, limit: usize) -> Result<Vec<Hit>, ToolExecutionError> {
	Ok(
		xml::children(feed, "entry", &["title", "summary", "id", "published"])
			.map_err(|e| {
				ToolExecutionError::other(format!("the answer is not an Atom feed: {e}"))
			})?
			.into_iter()
			.take(limit)
			.map(|entry| Hit {
				title: xml::one_line(&[entry.text("title").to_string()]),
				url: entry.text("id").trim().to_string(),
				snippet: xml::one_line(&[entry.text("summary").to_string()]),
				date: dates::iso(entry.text("published")).unwrap_or_default(),
			})
			.filter(|hit| !hit.url.is_empty())
			.collect(),
	)
}
