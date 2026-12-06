//! Brave Search. It needs a key, and it needs to be told that gzip is acceptable.

use crate::loop_v1::dotenv::Keys;
use rig::tool::ToolExecutionError;
use serde_json::Value;
use url::Url;

use super::{Endpoints, Hit};
use crate::loop_v1::tools::{dates, http};
/// Brave Search. It needs a key, and it needs to be told that gzip is acceptable.
pub(super) async fn brave(
	query: &str,
	site: Option<&str>,
	days: Option<u32>,
	limit: usize,
	endpoints: &Endpoints,
	keys: &Keys,
) -> Result<Vec<Hit>, ToolExecutionError> {
	let key = keys.get("brave").unwrap_or_default();
	let mut url = Url::parse(&endpoints.brave)
		.map_err(|e| ToolExecutionError::other(format!("invalid address: {e}")))?;
	let mut full = query.to_string();
	if let Some(site) = site {
		full.push_str(" site:");
		full.push_str(site);
	}
	url.query_pairs_mut()
		.append_pair("q", &full)
		.append_pair("count", &limit.to_string());
	if let Some(window) = days.and_then(brave_window) {
		url.query_pairs_mut().append_pair("freshness", window);
	}
	let answer = http::get(
		&url,
		"application/json",
		&[("x-subscription-token", key), ("accept-encoding", "gzip")],
	)
	.await?;
	if !answer.ok() {
		return Err(http::refused(&answer));
	}
	Ok(brave_rows(&http::json(&answer)?, limit))
}

pub(super) fn brave_window(days: u32) -> Option<&'static str> {
	match days {
		1 => Some("pd"),
		2..=7 => Some("pw"),
		8..=31 => Some("pm"),
		32..=365 => Some("py"),
		_ => None,
	}
}

fn brave_rows(found: &Value, limit: usize) -> Vec<Hit> {
	found
		.pointer("/web/results")
		.and_then(Value::as_array)
		.map(|rows| {
			rows.iter()
				.take(limit)
				.filter_map(|row| {
					Some(Hit {
						title: row.get("title")?.as_str()?.trim().to_string(),
						url: row.get("url")?.as_str()?.trim().to_string(),
						snippet: row
							.get("description")
							.and_then(Value::as_str)
							.unwrap_or("")
							.trim()
							.to_string(),
						date: ["page_age", "page_fetched", "age"]
							.iter()
							.filter_map(|field| row.get(field).and_then(Value::as_str))
							.find_map(dates::iso)
							.unwrap_or_default(),
					})
				})
				.collect()
		})
		.unwrap_or_default()
}
