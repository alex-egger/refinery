//! GDELT's DOC API: news articles, over the last three months unless a window is given. Its
//! articles are asked for by other tools too, through [`gdelt_hits`].

use rig::tool::ToolExecutionError;
use serde_json::Value;
use url::Url;

use super::{Endpoints, Hit};
use crate::loop_v1::tools::{dates, http};
/// The articles of GDELT's DOC API, for another tool: `watch` keeps the new ones and a volume
/// line by day.
pub(crate) async fn gdelt_hits(
	query: &str,
	site: Option<&str>,
	limit: usize,
	endpoints: &Endpoints,
) -> Result<Vec<Hit>, ToolExecutionError> {
	gdelt(query, site, limit, endpoints).await
}
/// GDELT's DOC API: news articles, over the last three months unless a window is given.
pub(super) async fn gdelt(
	query: &str,
	site: Option<&str>,
	limit: usize,
	endpoints: &Endpoints,
) -> Result<Vec<Hit>, ToolExecutionError> {
	let mut url = Url::parse(&endpoints.gdelt)
		.map_err(|e| ToolExecutionError::other(format!("invalid address: {e}")))?;
	let mut full = query.to_string();
	if let Some(site) = site {
		full.push_str(" domain:");
		full.push_str(site);
	}
	url.query_pairs_mut()
		.append_pair("query", &full)
		.append_pair("mode", "artlist")
		.append_pair("maxrecords", &limit.to_string())
		.append_pair("format", "json");
	let answer = http::get(&url, "application/json", &[]).await?;
	if !answer.ok() {
		return Err(http::refused(&answer));
	}
	// An empty answer is `{}`: nothing matched, which is not an error.
	Ok(gdelt_articles(&http::json(&answer)?, limit))
}

pub(super) fn gdelt_articles(found: &Value, limit: usize) -> Vec<Hit> {
	found
		.pointer("/articles")
		.and_then(Value::as_array)
		.map(|rows| {
			rows.iter()
				.take(limit)
				.filter_map(|row| {
					let url = row.get("url")?.as_str()?.trim();
					if url.is_empty() {
						return None;
					}
					let country = row
						.get("sourcecountry")
						.and_then(Value::as_str)
						.unwrap_or("");
					Some(Hit {
						title: row
							.get("title")
							.and_then(Value::as_str)
							.unwrap_or("")
							.trim()
							.to_string(),
						url: url.to_string(),
						snippet: if country.is_empty() {
							String::new()
						} else {
							format!("source country: {country}")
						},
						date: dates::any(
							row.get("seendate").and_then(Value::as_str).unwrap_or(""),
						)
						.unwrap_or_default(),
					})
				})
				.collect()
		})
		.unwrap_or_default()
}
