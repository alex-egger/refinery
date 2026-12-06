//! DuckDuckGo's HTML endpoint, as `docs_search` reads it too.

use rig::tool::ToolExecutionError;
use url::Url;

use super::{Endpoints, Hit};
use crate::loop_v1::tools::{http, web};
/// DuckDuckGo's HTML endpoint, as `docs_search` reads it.
pub(super) async fn duckduckgo(
	query: &str,
	site: Option<&str>,
	days: Option<u32>,
	limit: usize,
	endpoints: &Endpoints,
) -> Result<Vec<Hit>, ToolExecutionError> {
	let mut url = Url::parse(&endpoints.duckduckgo)
		.map_err(|e| ToolExecutionError::other(format!("invalid address: {e}")))?;
	let mut full = query.to_string();
	if let Some(site) = site {
		full.push_str(" site:");
		full.push_str(site);
	}
	// `wt-wt`: no region.
	url.query_pairs_mut()
		.append_pair("q", &full)
		.append_pair("kl", "wt-wt");
	if let Some(window) = days.and_then(window) {
		url.query_pairs_mut().append_pair("df", window);
	}
	let answer = http::get(&url, "text/html, */*;q=0.5", &[]).await?;
	if !answer.ok() {
		return Err(http::refused(&answer));
	}
	Ok(
		web::parse_search_results(&String::from_utf8_lossy(&answer.body), limit)
			.into_iter()
			.map(|found| Hit {
				title: found.title,
				url: found.url,
				snippet: found.snippet,
				date: String::new(),
			})
			.collect(),
	)
}

/// The window a number of days is nearest to, as DuckDuckGo and Brave name them.
pub(super) fn window(days: u32) -> Option<&'static str> {
	match days {
		1 => Some("d"),
		2..=7 => Some("w"),
		8..=31 => Some("m"),
		32..=365 => Some("y"),
		_ => None,
	}
}
