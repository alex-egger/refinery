//! Bounded native documentation search and HTTP text fetching.

use std::{sync::LazyLock, time::Duration};

use futures::StreamExt;

use reqwest::{Client, ClientBuilder, redirect::Policy};
use rig::tool::{Tool, ToolContext, ToolExecutionError};
use scraper::{Html, Selector};
use serde::Deserialize;
use serde_json::{Value, json};
use url::Url;

const DEFAULT_MAX_CHARS: usize = 24_000;
const MAX_CHARS: usize = 60_000;
const MAX_RESPONSE_BYTES: usize = 4 * 1024 * 1024;
pub(super) const USER_AGENT: &str = "refinery/1 (+https://github.com/)";
/// The whole of one request: connecting, sending and reading the body.
pub(super) const TOTAL_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Deserialize)]
pub struct WebFetchArgs {
	pub url: String,
	#[serde(default)]
	pub max_chars: Option<usize>,
	/// `text` converts HTML; `raw` returns the decoded source.
	#[serde(default)]
	pub format: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct DocsSearchArgs {
	pub query: String,
	#[serde(default)]
	pub max_results: Option<usize>,
	#[serde(default)]
	pub site: Option<String>,
}

pub struct WebFetch;
pub struct DocsSearch;

impl Tool for WebFetch {
	const NAME: &'static str = "web_fetch";
	type Error = ToolExecutionError;
	type Args = WebFetchArgs;
	type Output = String;

	fn description(&self) -> String {
		"Fetch a documentation URL with a bounded HTTP GET and HTML-to-text extraction."
			.to_string()
	}

	fn parameters(&self) -> Value {
		json!({"type":"object","required":["url"],"properties":{
			"url":{"type":"string","description":"Absolute http/https URL"},
			"max_chars":{"type":"integer","description":"Body cap (default 24000, max 60000)"},
			"format":{"type":"string","enum":["text","raw"],"description":"Default text; raw preserves markup"}
		}})
	}

	async fn call(
		&self,
		_ctx: &mut ToolContext,
		args: Self::Args,
	) -> Result<String, Self::Error> {
		web_fetch_exec(args).await
	}
}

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

struct Fetched {
	final_url: String,
	status: u16,
	content_type: String,
	body: Vec<u8>,
	byte_truncated: bool,
}

/// An HTTP client as the web tools build it, before it is told where it may go.
pub(super) fn client_builder() -> Result<ClientBuilder, ToolExecutionError> {
	crate::install_tls_provider();
	Ok(Client::builder()
		.user_agent(USER_AGENT)
		.connect_timeout(Duration::from_secs(10))
		.timeout(TOTAL_TIMEOUT)
		.gzip(true)
		.brotli(true)
		.deflate(true))
}

fn client() -> Result<Client, ToolExecutionError> {
	client_builder()?
		.redirect(Policy::limited(5))
		.build()
		.map_err(|e| ToolExecutionError::other(format!("HTTP client setup failed: {e}")))
}

async fn fetch(url: &Url) -> Result<Fetched, ToolExecutionError> {
	let response = client()?
		.get(url.as_str())
		.header(
			"accept",
			"text/html,application/xhtml+xml,application/json,text/plain;q=0.9,*/*;q=0.2",
		)
		.send()
		.await
		.map_err(|e| ToolExecutionError::other(format!("request failed: {e}")))?;
	let final_url = response.url().to_string();
	let status = response.status().as_u16();
	let content_type = response
		.headers()
		.get("content-type")
		.and_then(|v| v.to_str().ok())
		.unwrap_or("")
		.chars()
		.take(120)
		.collect::<String>();
	if is_binary(&content_type) {
		return Err(ToolExecutionError::other(format!(
			"refusing binary response ({content_type}); download it explicitly before using pdf_read"
		)));
	}
	let mut body = Vec::new();
	let mut byte_truncated = false;
	let mut stream = response.bytes_stream();
	while let Some(chunk) = stream.next().await {
		let chunk = chunk
			.map_err(|e| ToolExecutionError::other(format!("response read failed: {e}")))?;
		let remaining = MAX_RESPONSE_BYTES.saturating_sub(body.len());
		let take = remaining.min(chunk.len());
		body.extend_from_slice(&chunk[..take]);
		if take < chunk.len() || body.len() == MAX_RESPONSE_BYTES {
			byte_truncated = true;
			break;
		}
	}
	Ok(Fetched {
		final_url,
		status,
		content_type,
		body,
		byte_truncated,
	})
}

pub(super) async fn web_fetch_exec(args: WebFetchArgs) -> Result<String, ToolExecutionError> {
	let url = parse_http_url(&args.url)?;
	let raw = args.format.as_deref().unwrap_or("text");
	if raw != "text" && raw != "raw" {
		return Err(ToolExecutionError::other("format must be `text` or `raw`"));
	}
	let max_chars = args
		.max_chars
		.unwrap_or(DEFAULT_MAX_CHARS)
		.clamp(1, MAX_CHARS);
	let page = fetch(&url).await?;
	let is_html = page.content_type.to_ascii_lowercase().contains("html")
		|| (page.content_type.is_empty() && page.body.starts_with(b"<"));
	let decoded = String::from_utf8_lossy(&page.body);
	let rendered = if raw == "text" && is_html {
		let html = html2text::from_read(page.body.as_slice(), 100)
			.map_err(|e| ToolExecutionError::other(format!("HTML conversion failed: {e}")))?;
		normalize_text(&html)
	} else {
		normalize_text(&decoded)
	};
	let (body, truncated) = truncate(rendered, max_chars);
	Ok(format!(
		"web_fetch: status={} final_url={} content_type={} bytes={} truncated={}\n{}",
		page.status,
		page.final_url,
		if page.content_type.is_empty() {
			"unknown"
		} else {
			&page.content_type
		},
		page.body.len(),
		truncated || page.byte_truncated,
		body
	))
}

pub(super) async fn docs_search_exec(
	args: DocsSearchArgs,
) -> Result<String, ToolExecutionError> {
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
struct SearchResult {
	title: String,
	url: String,
	snippet: String,
}

static RESULT: LazyLock<Selector> = LazyLock::new(|| Selector::parse("div.result").unwrap());
static LINK: LazyLock<Selector> = LazyLock::new(|| Selector::parse("a.result__a").unwrap());
static SNIPPET: LazyLock<Selector> =
	LazyLock::new(|| Selector::parse(".result__snippet").unwrap());

fn parse_search_results(html: &str, limit: usize) -> Vec<SearchResult> {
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

/// An http/https URL a web tool will open: with a host and without credentials.
pub(super) fn parse_http_url(raw: &str) -> Result<Url, ToolExecutionError> {
	let url = Url::parse(raw.trim())
		.map_err(|e| ToolExecutionError::other(format!("invalid URL: {e}")))?;
	validate_http_url(&url)?;
	Ok(url)
}

pub(super) fn validate_http_url(url: &Url) -> Result<(), ToolExecutionError> {
	if !matches!(url.scheme(), "http" | "https") {
		return Err(ToolExecutionError::other(
			"only http/https URLs are allowed",
		));
	}
	if url.host_str().is_none() {
		return Err(ToolExecutionError::other("URL must include a host"));
	}
	if !url.username().is_empty() || url.password().is_some() {
		return Err(ToolExecutionError::other(
			"credential-bearing URLs are not allowed",
		));
	}
	Ok(())
}

fn is_binary(content_type: &str) -> bool {
	let mime = content_type
		.split(';')
		.next()
		.unwrap_or("")
		.trim()
		.to_ascii_lowercase();
	!mime.is_empty()
		&& !mime.starts_with("text/")
		&& !mime.contains("json")
		&& !mime.contains("xml")
		&& !mime.contains("javascript")
		&& !mime.contains("html")
		&& !mime.contains("x-www-form-urlencoded")
}

fn collapse(input: &str) -> String {
	input.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn normalize_text(input: &str) -> String {
	let mut output = String::new();
	let mut blank = false;
	for line in input.lines() {
		let line = line
			.trim_end()
			.chars()
			.filter(|c| !c.is_control() || *c == '\t')
			.collect::<String>();
		if line.trim().is_empty() {
			if blank {
				continue;
			}
			blank = true;
		} else {
			blank = false;
		}
		output.push_str(&line);
		output.push('\n');
	}
	output.trim().to_string()
}

fn truncate(text: String, max: usize) -> (String, bool) {
	if text.chars().count() <= max {
		return (text, false);
	}
	let mut output: String = text.chars().take(max).collect();
	output.push_str("\n\n[...truncated; increase max_chars or fetch a narrower document]");
	(output, true)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn validates_urls_and_credentials() {
		assert!(parse_http_url("https://docs.rs/wreq").is_ok());
		assert!(parse_http_url("file:///etc/passwd").is_err());
		assert!(parse_http_url("https://user:pass@example.com").is_err());
	}

	#[test]
	fn extracts_documentation_text_and_bounds_output() {
		let html = html2text::from_read(
			"<html><body><h1>API</h1><p>Hello <b>docs</b>.</p></body></html>".as_bytes(),
			80,
		)
		.expect("render test HTML");
		let text = normalize_text(&html);
		assert!(text.contains("API"));
		assert!(text.contains("Hello"));
		assert!(text.contains("docs"));
		let (short, truncated) = truncate("abcdef".to_string(), 3);
		assert!(truncated);
		assert!(short.starts_with("abc"));
	}

	#[test]
	fn parses_duckduckgo_results_and_unwraps_redirects() {
		let html = r#"<div class="result"><a class="result__a" href="//duckduckgo.com/l/?uddg=https%3A%2F%2Fdocs.rs%2Fwreq">wreq docs</a><div class="result__snippet">HTTP client</div></div><div class="result"><a class="result__a" href="javascript:alert(1)">bad</a></div>"#;
		let results = parse_search_results(html, 5);
		assert_eq!(results.len(), 1);
		assert_eq!(results[0].title, "wreq docs");
		assert_eq!(results[0].url, "https://docs.rs/wreq");
		assert_eq!(results[0].snippet, "HTTP client");
	}

	/// Network smoke test for the TLS stack (rustls on `ring`, platform verifier):
	/// `cargo test --locked -- --ignored tls_smoke`
	#[tokio::test]
	#[ignore = "makes a real HTTPS request"]
	async fn tls_smoke() {
		let fetched = fetch(&Url::parse("https://example.com/").expect("url"))
			.await
			.expect("HTTPS fetch");
		assert!(!fetched.body.is_empty());
	}
}
