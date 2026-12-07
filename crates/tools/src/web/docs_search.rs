//! `docs_search`: technical documentation found through DuckDuckGo's HTML, with an optional
//! site filter and bounded results.

use std::sync::LazyLock;

use rig::tool::{Tool, ToolContext, ToolExecutionError};
use scraper::{Html, Selector};
use serde::Deserialize;
use serde_json::{Value, json};
use url::Url;

use super::{collapse, fetch, validate_http_url};

#[derive(Debug, Clone, Deserialize)]
pub struct DocsSearchArgs {
	pub query: String,
	#[serde(default)]
	pub max_results: Option<usize>,
	#[serde(default)]
	pub site: Option<String>,
}

pub struct DocsSearch;

impl Tool for DocsSearch {
	const NAME: &'static str = "docs_search";
	type Error = ToolExecutionError;
	type Args = DocsSearchArgs;
	type Output = String;

	fn description(&self) -> String {
		"Search technical docs via DuckDuckGo HTML; optional site filter; bounded results."
			.to_string()
	}

	fn parameters(&self) -> Value {
		json!({"type":"object","required":["query"],"properties":{
			"query":{"type":"string","description":"Documentation search query"},
			"max_results":{"type":"integer","description":"Results 1..10 (default 5)"},
			"site":{"type":"string","description":"Optional domain such as docs.rs"}
		}})
	}

	async fn call(
		&self,
		_ctx: &mut ToolContext,
		args: Self::Args,
	) -> Result<String, Self::Error> {
		docs_search_exec(args).await
	}
}

async fn docs_search_exec(args: DocsSearchArgs) -> Result<String, ToolExecutionError> {
	let query = args.query.trim();
	if query.is_empty() || query.chars().count() > 500 {
		return Err(ToolExecutionError::other(
			"query must contain 1..500 characters",
		));
	}
	let limit = args.max_results.unwrap_or(5).clamp(1, 10);
	let mut full_query = query.to_string();
	if let Some(site) = args
		.site
		.as_deref()
		.map(str::trim)
		.filter(|s| !s.is_empty())
	{
		if site.chars().count() > 200 || site.chars().any(char::is_whitespace) {
			return Err(ToolExecutionError::other("invalid site filter"));
		}
		full_query.push_str(" site:");
		full_query.push_str(site);
	}
	let mut url = Url::parse("https://html.duckduckgo.com/html/").expect("static URL");
	url.query_pairs_mut()
		.append_pair("q", &full_query)
		.append_pair("kl", "us-en");
	let page = fetch(&url).await?;
	let results = parse_search_results(&String::from_utf8_lossy(&page.body), limit);
	serde_json::to_string(&json!({
		"query": query,
		"count": results.len(),
		"results": results,
	}))
	.map_err(|e| ToolExecutionError::other(format!("cannot encode search results: {e}")))
}

#[derive(Debug, serde::Serialize, PartialEq, Eq)]
pub struct SearchResult {
	pub title: String,
	pub url: String,
	pub snippet: String,
}

static RESULT: LazyLock<Selector> = LazyLock::new(|| Selector::parse("div.result").unwrap());
static LINK: LazyLock<Selector> = LazyLock::new(|| Selector::parse("a.result__a").unwrap());
static SNIPPET: LazyLock<Selector> =
	LazyLock::new(|| Selector::parse(".result__snippet").unwrap());

pub fn parse_search_results(html: &str, limit: usize) -> Vec<SearchResult> {
	let document = Html::parse_document(html);
	let mut results = Vec::new();
	for result in document.select(&RESULT) {
		let Some(link) = result.select(&LINK).next() else {
			continue;
		};
		let Some(href) = link.value().attr("href") else {
			continue;
		};
		let Some(url) = resolve_result_url(href) else {
			continue;
		};
		let title = collapse(&link.text().collect::<String>());
		let snippet = result
			.select(&SNIPPET)
			.next()
			.map(|node| collapse(&node.text().collect::<String>()))
			.unwrap_or_default();
		results.push(SearchResult {
			title: title.chars().take(200).collect(),
			url,
			snippet: snippet.chars().take(400).collect(),
		});
		if results.len() == limit {
			break;
		}
	}
	results
}

fn resolve_result_url(href: &str) -> Option<String> {
	let base = Url::parse("https://duckduckgo.com/").ok()?;
	let mut url = base.join(href).ok()?;
	for _ in 0..3 {
		if !url
			.host_str()
			.is_some_and(|h| h.ends_with("duckduckgo.com"))
			|| url.path() != "/l/"
		{
			break;
		}
		let target = url.query_pairs().find(|(k, _)| k == "uddg")?.1.into_owned();
		url = Url::parse(&target).ok()?;
	}
	if url
		.host_str()
		.is_some_and(|h| h.ends_with("duckduckgo.com"))
	{
		return None;
	}
	validate_http_url(&url).ok()?;
	Some(url.to_string())
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn parses_duckduckgo_results_and_unwraps_redirects() {
		let html = r#"<div class="result"><a class="result__a" href="//duckduckgo.com/l/?uddg=https%3A%2F%2Fdocs.rs%2Fwreq">wreq docs</a><div class="result__snippet">HTTP client</div></div><div class="result"><a class="result__a" href="javascript:alert(1)">bad</a></div>"#;
		let results = parse_search_results(html, 5);
		assert_eq!(results.len(), 1);
		assert_eq!(results[0].title, "wreq docs");
		assert_eq!(results[0].url, "https://docs.rs/wreq");
		assert_eq!(results[0].snippet, "HTTP client");
	}
}
