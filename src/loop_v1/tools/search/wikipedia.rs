//! Wikipedia's search API. Its hits have no publication date.

use rig::tool::ToolExecutionError;
use serde_json::Value;
use url::Url;

use super::{Endpoints, Hit};
use crate::loop_v1::tools::{http, xml};
/// Wikipedia's search API. Its hits have no publication date.
pub(super) async fn wikipedia(
	query: &str,
	limit: usize,
	endpoints: &Endpoints,
) -> Result<Vec<Hit>, ToolExecutionError> {
	let mut url = Url::parse(&endpoints.wikipedia)
		.map_err(|e| ToolExecutionError::other(format!("invalid address: {e}")))?;
	url.query_pairs_mut()
		.append_pair("action", "query")
		.append_pair("list", "search")
		.append_pair("srsearch", query)
		.append_pair("srlimit", &limit.to_string())
		.append_pair("format", "json")
		.append_pair("formatversion", "2");
	let answer = http::get(&url, "application/json", &[]).await?;
	let found = http::json(&answer)?;
	Ok(wikipedia_rows(
		&found,
		&wikipedia_base(&endpoints.wikipedia),
	))
}

/// Where a Wikipedia hit points: the same Wikipedia that was asked.
fn wikipedia_base(endpoint: &str) -> String {
	Url::parse(endpoint)
		.ok()
		.map(|url| url.origin().ascii_serialization())
		.unwrap_or_default()
}

fn wikipedia_rows(found: &Value, base: &str) -> Vec<Hit> {
	found
		.pointer("/query/search")
		.and_then(Value::as_array)
		.map(|rows| {
			rows.iter()
				.filter_map(|row| {
					let title = row.get("title")?.as_str()?;
					let page = row.get("pageid")?.as_i64()?;
					Some(Hit {
						title: title.to_string(),
						url: format!("{base}?curid={page}"),
						snippet: xml::without_markup(
							row.get("snippet").and_then(Value::as_str).unwrap_or(""),
						),
						date: String::new(),
					})
				})
				.collect()
		})
		.unwrap_or_default()
}
