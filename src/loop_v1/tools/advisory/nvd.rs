//! The asking of NVD: one request with its rate limiting named, the window and the page it is
//! asked for, and NVD's own form of a moment.

use rig::tool::ToolExecutionError;
use serde_json::Value;

use super::Endpoints;
use crate::loop_v1::tools::{dates, http, ioc::nvd, osint_lookup::under};

/// NVD's own form of a moment: `2026-12-05T00:00:00.000`.
pub(super) fn stamp(unix: i64) -> String {
	format!("{}.000", dates::stamp(unix).trim_end_matches('Z'))
}
/// One ask of NVD, with the pause it wants between two requests. A source that is limiting says
/// so, and nothing else about it is guessed.
pub(super) async fn ask(
	endpoints: &Endpoints,
	pairs: &[(&str, &str)],
) -> Result<Value, ToolExecutionError> {
	let mut url = under(&endpoints.nvd, "")?;
	url.query_pairs_mut().extend_pairs(pairs.iter().copied());
	let answer = nvd(&url).await?;
	// NVD says a rate limit with a 429 or a 403, and names it in its body.
	let body = String::from_utf8_lossy(&answer.body).to_ascii_lowercase();
	let limiting = answer.status == 429 || (answer.status == 403 && body.contains("rate"));
	if limiting {
		return Err(ToolExecutionError::other(
			"NVD is limiting this address: without a key it allows five requests in thirty \
			 seconds. Wait a while and ask again",
		));
	}
	if !answer.ok() {
		return Err(http::refused(&answer));
	}
	http::json(&answer)
}

/// The page to ask for when a list is longer than what is shown: NVD lists the oldest first and
/// takes no sort, so the newest are at its end.
pub(super) fn last_page(total: u64, shown: usize) -> Option<u64> {
	(total > shown as u64).then(|| total - shown as u64)
}

/// What NVD published with `keyword` between two moments, the newest first, and how many it
/// counts. One request when the list is short enough to come whole; two when it is not.
pub(super) async fn found(
	endpoints: &Endpoints,
	keyword: &str,
	from: i64,
	to: i64,
	shown: usize,
) -> Result<(u64, Vec<Value>), ToolExecutionError> {
	let (start, end, size) = (stamp(from), stamp(to), shown.to_string());
	let mut pairs = vec![
		("keywordSearch", keyword),
		("pubStartDate", start.as_str()),
		("pubEndDate", end.as_str()),
		("resultsPerPage", size.as_str()),
	];
	let first = ask(endpoints, &pairs).await?;
	let total = first["totalResults"].as_u64().unwrap_or(0);
	let mut listed = first["vulnerabilities"]
		.as_array()
		.cloned()
		.unwrap_or_default();
	if let Some(last) = last_page(total, shown) {
		let last = last.to_string();
		pairs.push(("startIndex", last.as_str()));
		listed = ask(endpoints, &pairs).await?["vulnerabilities"]
			.as_array()
			.cloned()
			.unwrap_or_default();
	}
	let mut cves: Vec<Value> = listed.into_iter().map(|item| item["cve"].clone()).collect();
	newest_first(&mut cves);
	cves.truncate(shown);
	Ok((total, cves))
}

pub(super) fn published(cve: &Value) -> &str {
	cve["published"].as_str().unwrap_or("")
}

/// The records NVD listed, the most recently published first.
pub(super) fn newest_first(cves: &mut [Value]) {
	cves.sort_by(|a, b| published(b).cmp(published(a)));
}
