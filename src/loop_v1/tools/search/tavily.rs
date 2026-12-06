//! Tavily. It needs a key, which goes in a header and never in the question.

use crate::loop_v1::dotenv::Keys;
use rig::tool::ToolExecutionError;
use serde_json::{Value, json};
use url::Url;

use super::{Endpoints, Hit};
use crate::loop_v1::tools::{dates, http};
/// Tavily. It needs a key, which goes in a header and never in the question.
pub(super) async fn tavily(
	query: &str,
	site: Option<&str>,
	days: Option<u32>,
	limit: usize,
	endpoints: &Endpoints,
	keys: &Keys,
) -> Result<Vec<Hit>, ToolExecutionError> {
	let key = keys.get("tavily").unwrap_or_default();
	let url = Url::parse(&endpoints.tavily)
		.map_err(|e| ToolExecutionError::other(format!("invalid address: {e}")))?;
	let mut body = json!({
		"query": query,
		"topic": "general",
		"search_depth": "basic",
		"max_results": limit,
		"include_answer": false,
	});
	if let Some(site) = site {
		body["include_domains"] = json!([site]);
	}
	if let Some(days) = days {
		body["days"] = json!(days);
	}
	let bearer = format!("Bearer {key}");
	let answer = http::post_json(&url, &body, &[("authorization", &bearer)]).await?;
	if !answer.ok() {
		return Err(http::refused(&answer));
	}
	Ok(tavily_rows(&http::json(&answer)?, limit))
}

fn tavily_rows(found: &Value, limit: usize) -> Vec<Hit> {
	found
		.pointer("/results")
		.and_then(Value::as_array)
		.map(|rows| {
			rows.iter()
				.take(limit)
				.filter_map(|row| {
					Some(Hit {
						title: row.get("title")?.as_str()?.trim().to_string(),
						url: row.get("url")?.as_str()?.trim().to_string(),
						snippet: row
							.get("content")
							.and_then(Value::as_str)
							.unwrap_or("")
							.trim()
							.to_string(),
						date: ["published_date", "published_at"]
							.iter()
							.filter_map(|field| row.get(field).and_then(Value::as_str))
							.find_map(dates::any)
							.unwrap_or_default(),
					})
				})
				.collect()
		})
		.unwrap_or_default()
}
