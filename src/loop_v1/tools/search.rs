//! `web_search`: the web through several sources, each answer saying which one it came from.
//!
//! A hit is not a source. `web_fetch` makes it one, with a number to cite. Four of the sources
//! need no key; two add themselves when one is set in `[keys]`.

use rig::tool::{Tool, ToolContext, ToolExecutionError};
use serde::Deserialize;
use serde_json::{Value, json};
use url::Url;

use super::{dates, http, web, xml};
use crate::loop_v1::{dotenv::Keys, keys::keys, memory::now};

/// The most results one search returns unless told fewer.
const DEFAULT_RESULTS: usize = 8;
/// The most one search returns.
const MAX_RESULTS: usize = 25;
/// The most characters a query holds.
const QUERY_CHARS: usize = 500;
/// The most characters of a hit's text that are shown.
const SHOWN: usize = 400;

#[derive(Debug, Clone, Deserialize)]
pub struct WebSearchArgs {
	/// Words to search for.
	pub query: String,
	/// `auto` (a keyed source when one is set, else DuckDuckGo), `duckduckgo`, `wikipedia`,
	/// `arxiv`, `gdelt`, `brave` or `tavily`.
	#[serde(default)]
	pub backend: Option<String>,
	/// Only this domain, such as `example.com`, where the source can be told.
	#[serde(default)]
	pub site: Option<String>,
	/// Only results from the last N days, where the source can tell.
	#[serde(default)]
	pub days: Option<u32>,
	/// The most results to return: 8 unless asked, never more than 25.
	#[serde(default)]
	pub limit: Option<usize>,
}

pub struct WebSearch;

impl Tool for WebSearch {
	const NAME: &'static str = "web_search";
	type Error = ToolExecutionError;
	type Args = WebSearchArgs;
	type Output = String;

	fn description(&self) -> String {
		"Search the web. Backends: auto (Brave or Tavily when a key is set in [keys], else DuckDuckGo), duckduckgo, wikipedia, arxiv, gdelt, brave, tavily. A hit is not a source: fetch it with web_fetch to cite it."
			.to_string()
	}

	fn parameters(&self) -> Value {
		json!({"type":"object","required":["query"],"properties":{
			"query":{"type":"string","description":"What to search for, in 1..500 characters"},
			"backend":{"type":"string","enum":["auto","duckduckgo","wikipedia","arxiv","gdelt","brave","tavily"],"description":"Which source to ask (default auto)"},
			"site":{"type":"string","description":"Only this domain, such as example.com"},
			"days":{"type":"integer","description":"Only results from the last N days, where the source can tell"},
			"limit":{"type":"integer","description":"The most results to return (default 8, max 25)"}
		}})
	}

	async fn call(
		&self,
		_ctx: &mut ToolContext,
		args: Self::Args,
	) -> Result<String, Self::Error> {
		search_in(&args, &Endpoints::live(), &keys()).await
	}
}

/// Where each source is asked. The real one; a test gives its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Endpoints {
	pub duckduckgo: String,
	pub wikipedia: String,
	pub arxiv: String,
	pub gdelt: String,
	pub brave: String,
	pub tavily: String,
}

impl Endpoints {
	pub(crate) fn live() -> Self {
		Self {
			duckduckgo: "https://html.duckduckgo.com/html/".to_string(),
			wikipedia: "https://en.wikipedia.org/w/api.php".to_string(),
			arxiv: "https://export.arxiv.org/api/query".to_string(),
			gdelt: "https://api.gdeltproject.org/api/v2/doc/doc".to_string(),
			brave: "https://api.search.brave.com/res/v1/web/search".to_string(),
			tavily: "https://api.tavily.com/search".to_string(),
		}
	}
}

/// One result of a search.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Hit {
	pub title: String,
	pub url: String,
	pub snippet: String,
	/// `2026-12-01T10:00:00Z`, when the source says.
	pub date: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Backend {
	DuckDuckGo,
	Wikipedia,
	Arxiv,
	Gdelt,
	Brave,
	Tavily,
}

impl Backend {
	fn parse(word: &str) -> Option<Self> {
		match word.trim().to_ascii_lowercase().replace('_', "-").as_str() {
			"duckduckgo" | "ddg" => Some(Self::DuckDuckGo),
			"wikipedia" => Some(Self::Wikipedia),
			"arxiv" => Some(Self::Arxiv),
			"gdelt" => Some(Self::Gdelt),
			"brave" => Some(Self::Brave),
			"tavily" => Some(Self::Tavily),
			_ => None,
		}
	}

	fn name(self) -> &'static str {
		match self {
			Self::DuckDuckGo => "duckduckgo",
			Self::Wikipedia => "wikipedia",
			Self::Arxiv => "arxiv",
			Self::Gdelt => "gdelt",
			Self::Brave => "brave",
			Self::Tavily => "tavily",
		}
	}

	/// The key it needs, when it needs one.
	fn key(self) -> Option<&'static str> {
		match self {
			Self::Brave => Some("brave"),
			Self::Tavily => Some("tavily"),
			_ => None,
		}
	}

	/// Whether it can be told a domain and a number of days.
	fn filters(self) -> bool {
		matches!(self, Self::DuckDuckGo | Self::Brave | Self::Tavily)
	}

	async fn run(
		self,
		query: &str,
		site: Option<&str>,
		days: Option<u32>,
		limit: usize,
		endpoints: &Endpoints,
		keys: &Keys,
	) -> Result<Vec<Hit>, ToolExecutionError> {
		let hits = match self {
			Self::DuckDuckGo => duckduckgo(query, site, days, limit, endpoints).await,
			Self::Wikipedia => wikipedia(query, limit, endpoints).await,
			Self::Arxiv => arxiv(query, limit, endpoints).await,
			Self::Gdelt => gdelt(query, site, limit, endpoints).await,
			Self::Brave => brave(query, site, days, limit, endpoints, keys).await,
			Self::Tavily => tavily(query, site, days, limit, endpoints, keys).await,
		};
		hits.map_err(|error| {
			ToolExecutionError::other(format!(
				"{} could not be asked: {}",
				self.name(),
				keys.redact(&error.to_string())
			))
		})
	}
}

/// The tool's answer for given sources and keys, so a test can give its own.
pub(crate) async fn search_in(
	args: &WebSearchArgs,
	endpoints: &Endpoints,
	keys: &Keys,
) -> Result<String, ToolExecutionError> {
	let query = args.query.trim();
	if query.is_empty() || query.chars().count() > QUERY_CHARS {
		return Err(ToolExecutionError::other(
			"query must contain 1..500 characters",
		));
	}
	let limit = args.limit.unwrap_or(DEFAULT_RESULTS).clamp(1, MAX_RESULTS);
	let site = args
		.site
		.as_deref()
		.map(str::trim)
		.filter(|site| !site.is_empty());
	if let Some(site) = site
		&& (site.chars().count() > 200
			|| site.chars().any(char::is_whitespace)
			|| site.contains([':', '/']))
	{
		return Err(ToolExecutionError::other(
			"a site is a domain, such as example.com",
		));
	}
	let days = args.days.filter(|days| *days > 0);
	let backend = match args.backend.as_deref().map(str::trim) {
		None | Some("") | Some("auto") => [Backend::Brave, Backend::Tavily]
			.into_iter()
			.find(|backend| backend.key().is_some_and(|key| keys.get(key).is_some()))
			.unwrap_or(Backend::DuckDuckGo),
		Some(word) => Backend::parse(word).ok_or_else(|| {
			ToolExecutionError::other(format!(
				"`{word}` is not a backend: auto, duckduckgo, wikipedia, arxiv, gdelt, brave or tavily"
			))
		})?,
	};
	if let Some(key) = backend.key()
		&& keys.get(key).is_none()
	{
		return Err(ToolExecutionError::other(format!(
			"{} needs a key: set `{key}` in [keys] in the configuration, or leave `backend` out for one \
			 that needs none",
			backend.name()
		)));
	}
	let hits = backend
		.run(query, site, days, limit, endpoints, keys)
		.await?;
	let unfiltered = if site.is_some() && !backend.filters() {
		" · a domain is not asked of this source"
	} else if days.is_some() && !backend.filters() {
		" · a number of days is not asked of this source"
	} else {
		""
	};
	let mut out = format!(
		"web_search: {} · {} result(s) · asked {}{} · a hit is not a source: fetch it with web_fetch to \
		 cite it\n",
		backend.name(),
		hits.len(),
		now(),
		unfiltered
	);
	for (at, hit) in hits.iter().enumerate() {
		out.push_str(&format!("{}. {}", at + 1, hit.title));
		if !hit.url.is_empty() {
			out.push_str(&format!(" — {}", hit.url));
		}
		out.push('\n');
		let mut said = String::new();
		if !hit.date.is_empty() {
			said.push_str(&format!("published {} · ", &hit.date[..10]));
		}
		said.push_str(&cut(&hit.snippet, SHOWN));
		if !said.is_empty() {
			out.push_str(&format!("   {said}\n"));
		}
	}
	Ok(out)
}

/// The hits of a search for another tool, from the source `auto` would ask: a keyed one when a
/// key is set, else DuckDuckGo.
pub(crate) async fn hits_for(
	query: &str,
	site: Option<&str>,
	limit: usize,
	endpoints: &Endpoints,
	keys: &Keys,
) -> Result<Vec<Hit>, ToolExecutionError> {
	let backend = [Backend::Brave, Backend::Tavily]
		.into_iter()
		.find(|backend| backend.key().is_some_and(|key| keys.get(key).is_some()))
		.unwrap_or(Backend::DuckDuckGo);
	backend.run(query, site, None, limit, endpoints, keys).await
}

/// Which source [`hits_for`] would ask, by name, for a tool that says which source answered.
pub(crate) fn auto_backend_name(keys: &Keys) -> &'static str {
	[Backend::Brave, Backend::Tavily]
		.into_iter()
		.find(|backend| backend.key().is_some_and(|key| keys.get(key).is_some()))
		.unwrap_or(Backend::DuckDuckGo)
		.name()
}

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

fn cut(text: &str, max: usize) -> String {
	let mut cut: String = text.chars().take(max).collect();
	if cut.chars().count() < text.chars().count() {
		cut.push('…');
	}
	cut
}

/// DuckDuckGo's HTML endpoint, as `docs_search` reads it.
async fn duckduckgo(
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
fn window(days: u32) -> Option<&'static str> {
	match days {
		1 => Some("d"),
		2..=7 => Some("w"),
		8..=31 => Some("m"),
		32..=365 => Some("y"),
		_ => None,
	}
}

/// Wikipedia's search API. Its hits have no publication date.
async fn wikipedia(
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

/// arXiv's API, an Atom feed of papers. Each word of the query is looked for in every field.
async fn arxiv(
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

fn arxiv_entries(feed: &str, limit: usize) -> Result<Vec<Hit>, ToolExecutionError> {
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

/// GDELT's DOC API: news articles, over the last three months unless a window is given.
async fn gdelt(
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

fn gdelt_articles(found: &Value, limit: usize) -> Vec<Hit> {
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

/// Brave Search. It needs a key, and it needs to be told that gzip is acceptable.
async fn brave(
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

fn brave_window(days: u32) -> Option<&'static str> {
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

/// Tavily. It needs a key, which goes in a header and never in the question.
async fn tavily(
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

#[cfg(test)]
mod tests {
	use std::io::{Read, Write};

	use super::*;

	fn args(query: &str) -> WebSearchArgs {
		WebSearchArgs {
			query: query.to_string(),
			backend: None,
			site: None,
			days: None,
			limit: None,
		}
	}

	/// What the sources on this machine were asked, as the requests came.
	type Seen = std::sync::Arc<std::sync::Mutex<Vec<String>>>;

	/// Every source on this machine: what is answered depends on the path. The requests come
	/// back as they came, with a key shown as its length and never as itself.
	fn sources() -> (Endpoints, Seen) {
		let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
		let base = format!("http://{}", listener.local_addr().unwrap());
		let seen: Seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
		let log = std::sync::Arc::clone(&seen);
		std::thread::spawn(move || {
			// Until the test is over: a test asks for as many as it asks for.
			for stream in listener.incoming() {
				let Ok(mut stream) = stream else {
					break;
				};
				let mut buffer = [0; 8192];
				let read = stream.read(&mut buffer).unwrap_or(0);
				let request = String::from_utf8_lossy(&buffer[..read]).into_owned();
				let first = request.lines().next().unwrap_or("").to_string();
				let token: String = request
					.lines()
					.find(|line| {
						line.to_ascii_lowercase()
							.starts_with("x-subscription-token:")
					})
					.map(|line| line.split(':').nth(1).unwrap_or("").trim().to_string())
					.unwrap_or_default();
				let body = request.split("\r\n\r\n").nth(1).unwrap_or("").to_string();
				log.lock()
					.unwrap_or_else(|error| error.into_inner())
					.push(format!("{first} | token {} | {body}", token.len()));
				// By path alone: what is asked is in the query, which `seen` keeps.
				let asked_for = first
					.split_whitespace()
					.nth(1)
					.map(|path| path.split('?').next().unwrap_or(""));
				let answer = match asked_for {
					Some("/ddg") => (
						200,
						"text/html; charset=utf-8",
						r#"<div class="result"><a class="result__a" href="//duckduckgo.com/l/?uddg=https%3A%2F%2Fa.test%2Fisr">ISR <b>plans</b></a><div class="result__snippet">A collection plan.</div></div>"#.to_string(),
					),
					Some("/wiki") => (
						200,
						"application/json",
						r#"{"query":{"search":[{"title":"Signals intelligence","pageid":7,"snippet":"<span class=\"searchmatch\">Signals</span> intelligence is..."}]}}"#.to_string(),
					),
					Some("/arxiv") => (
						200,
						"application/atom+xml; charset=utf-8",
						r#"<feed xmlns="http://www.w3.org/2005/Atom"><entry><title>Wargaming
with language models</title><id>http://arxiv.org/abs/2401.03408v1</id><published>2024-01-08T16:01:36Z</published><summary>Escalation in LLM wargames &amp; more.</summary></entry></feed>"#
							.to_string(),
					),
					Some("/gdelt") => (
						200,
						"application/json",
						r#"{"articles":[{"url":"https://a.test/news1","url_mobile":"https://a.test/m","title":"Coast Guard buys cutters","seendate":"20261204T120000Z","language":"English","sourcecountry":"United States"},{"url":"https://a.test/news2","title":"Second","seendate":"20261205T093000Z","sourcecountry":"Germany"}]}"#
							.to_string(),
					),
					Some("/gdelt-busy") => {
						(429, "application/json", r#"{"error":"rate limited"}"#.to_string())
					}
					Some("/brave") if token == "BSAtestkey0123456789" => (
						200,
						"application/json",
						r#"{"web":{"results":[{"title":"Maritime ISR","url":"https://a.test/isr","description":"Collection from the sea.","page_age":"2026-11-30T00:00:00Z"},{"title":"No url","description":"x"}]}}"#
							.to_string(),
					),
					Some("/brave") => (
						401,
						"application/json",
						// The source says the key back, as some do.
						format!(r#"{{"message":"key {token} is not accepted"}}"#),
					),
					Some("/tavily") => (
						200,
						"application/json",
						r#"{"results":[{"title":"Hulls","url":"https://a.test/hulls","content":"Twelve are requested.","published_date":"Mon, 01 Dec 2026 10:00:00 GMT"}]}"#
							.to_string(),
					),
					_ => (404, "text/plain", "nothing here".to_string()),
				};
				write!(
					stream,
					"HTTP/1.1 {} X\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
					answer.0,
					answer.1,
					answer.2.len(),
					answer.2
				)
				.unwrap();
			}
		});
		(
			Endpoints {
				duckduckgo: format!("{base}/ddg"),
				wikipedia: format!("{base}/wiki"),
				arxiv: format!("{base}/arxiv"),
				gdelt: format!("{base}/gdelt"),
				brave: format!("{base}/brave"),
				tavily: format!("{base}/tavily"),
			},
			seen,
		)
	}

	fn keyed() -> Keys {
		serde_json::from_str(
			r#"{"brave":"BSAtestkey0123456789","tavily":"tvly-testkey0123456789xyz"}"#,
		)
		.unwrap()
	}

	async fn says(result: Result<String, ToolExecutionError>) -> String {
		match result {
			Ok(found) => panic!("the call was followed: {found}"),
			Err(error) => error.to_string(),
		}
	}

	#[tokio::test]
	async fn every_source_is_read_in_its_own_shape() {
		let (endpoints, seen) = sources();
		let mut call = args("maritime ISR collection");
		for backend in ["duckduckgo", "wikipedia", "arxiv", "gdelt"] {
			call.backend = Some(backend.to_string());
			let found = search_in(&call, &endpoints, &Keys::default())
				.await
				.unwrap();
			assert!(
				found.starts_with(&format!("web_search: {backend} · ")),
				"{found}"
			);
			match backend {
				"duckduckgo" => assert!(
					found.contains("1. ISR plans — https://a.test/isr\n   A collection plan.\n"),
					"{found}"
				),
				"wikipedia" => assert!(
					found.contains("1. Signals intelligence — http://127.0.0.1:") && found.contains("?curid=7\n   Signals intelligence is...\n"),
					"{found}"
				),
				"arxiv" => assert!(
					found.contains("1. Wargaming with language models — http://arxiv.org/abs/2401.03408v1\n   published 2024-01-08 · Escalation in LLM wargames & more.\n"),
					"{found}"
				),
				_ => {
					assert!(
						found.contains("1. Coast Guard buys cutters — https://a.test/news1\n   published 2026-12-04 · source country: United States\n"),
						"{found}"
					);
					assert!(
						found.contains("2. Second — https://a.test/news2\n   published 2026-12-05 · source country: Germany\n"),
						"{found}"
					);
				}
			}
		}
		// The keyed ones, with their keys, asked for a domain and a window.
		call.backend = Some("brave".to_string());
		call.site = Some("a.test".to_string());
		call.days = Some(3);
		let found = search_in(&call, &endpoints, &keyed()).await.unwrap();
		assert!(
			found.contains("1. Maritime ISR — https://a.test/isr\n   published 2026-11-30 · Collection from the sea.\n"),
			"{found}"
		);
		call.backend = Some("tavily".to_string());
		let found = search_in(&call, &endpoints, &keyed()).await.unwrap();
		assert!(
			found.contains(
				"1. Hulls — https://a.test/hulls\n   published 2026-12-01 · Twelve are requested.\n"
			),
			"{found}"
		);

		// What was asked of each, as it was asked.
		let asked = seen.lock().unwrap().clone();
		let line = |path: &str| {
			asked
				.iter()
				.find(|line| line.contains(path))
				.cloned()
				.unwrap_or_default()
		};
		let ddg = line("/ddg");
		assert!(
			ddg.starts_with("GET /ddg?q=maritime+ISR+collection&kl=wt-wt "),
			"{ddg}"
		);
		let brave = line("/brave");
		assert!(
			brave.contains("site%3Aa.test")
				&& brave.contains("freshness=pw")
				&& brave.contains("count=8")
				&& brave.contains("| token 20 |"),
			"{brave}"
		);
		let tavily = line("/tavily");
		assert!(
			tavily.contains("include_domains")
				&& tavily.contains("\"days\":3")
				&& !tavily.contains("tvly-testkey"),
			"{tavily}"
		);
		assert!(
			line("/arxiv")
				.contains("search_query=all%3Amaritime+AND+all%3AISR+AND+all%3Acollection"),
			"{}",
			line("/arxiv")
		);
		assert!(
			line("/gdelt").contains("maxrecords=8&format=json"),
			"{}",
			line("/gdelt")
		);
	}

	#[tokio::test]
	async fn a_domain_and_a_window_are_asked_only_where_they_mean_something() {
		let (endpoints, seen) = sources();
		let mut call = args("coast guard");
		call.backend = Some("gdelt".to_string());
		call.site = Some("a.test".to_string());
		call.days = Some(7);
		let found = search_in(&call, &endpoints, &Keys::default())
			.await
			.unwrap();
		assert!(
			found.contains("a domain is not asked of this source"),
			"{found}"
		);
		call.backend = Some("arxiv".to_string());
		call.site = None;
		let found = search_in(&call, &endpoints, &Keys::default())
			.await
			.unwrap();
		assert!(
			found.contains("a number of days is not asked of this source"),
			"{found}"
		);
		// GDELT takes a domain in its own way.
		let asked = seen.lock().unwrap().join("\n");
		assert!(
			asked.contains("query=coast+guard+domain%3Aa.test"),
			"{asked}"
		);
	}

	#[tokio::test]
	async fn auto_uses_a_keyed_source_only_when_its_key_is_set() {
		let (endpoints, _) = sources();
		let found = search_in(&args("anything"), &endpoints, &Keys::default())
			.await
			.unwrap();
		assert!(found.starts_with("web_search: duckduckgo · "), "{found}");
		let found = search_in(&args("anything"), &endpoints, &keyed())
			.await
			.unwrap();
		assert!(found.starts_with("web_search: brave · "), "{found}");
	}

	#[tokio::test]
	async fn a_keyed_source_without_a_key_says_how_to_give_one_and_a_refusal_never_shows_it() {
		let (endpoints, _) = sources();
		let mut call = args("anything");
		call.backend = Some("tavily".to_string());
		let said = says(search_in(&call, &endpoints, &Keys::default()).await).await;
		assert!(
			said.contains("tavily needs a key: set `tavily` in [keys]"),
			"{said}"
		);

		// A key the source refuses comes back as its status; the key itself does not.
		let mut wrong = keyed();
		wrong.brave = Some("BSAwrongkey0123456789".to_string());
		call.backend = Some("brave".to_string());
		let said = says(search_in(&call, &endpoints, &wrong).await).await;
		assert!(
			said.contains("brave could not be asked: 127.0.0.1 answered 401"),
			"{said}"
		);
		assert!(said.contains("key [key] is not accepted"), "{said}");
		assert!(!said.contains("BSAwrongkey"), "{said}");

		// A source that is limiting its answers says so.
		let mut busy = Endpoints::live();
		busy.gdelt = format!(
			"{}/gdelt-busy",
			Url::parse(&endpoints.gdelt)
				.unwrap()
				.origin()
				.ascii_serialization()
		);
		call.backend = Some("gdelt".to_string());
		let said = says(search_in(&call, &busy, &Keys::default()).await).await;
		assert!(
			said.contains(
				"gdelt could not be asked: 127.0.0.1 answered 429 (the source is limiting"
			),
			"{said}"
		);
	}

	#[tokio::test]
	async fn a_call_that_cannot_be_followed_says_what_is_wrong() {
		let (endpoints, _) = sources();
		for (call, wanted) in [
			(args("   "), "query must contain 1..500 characters"),
			(
				args(&"x".repeat(501)),
				"query must contain 1..500 characters",
			),
			(
				WebSearchArgs {
					backend: Some("google".to_string()),
					..args("x")
				},
				"`google` is not a backend: auto, duckduckgo",
			),
			(
				WebSearchArgs {
					site: Some("https://a.test/x".to_string()),
					..args("x")
				},
				"a site is a domain",
			),
		] {
			let said = says(search_in(&call, &endpoints, &Keys::default()).await).await;
			assert!(said.contains(wanted), "{said}");
		}
	}

	#[test]
	fn the_shapes_are_read_from_fixtures() {
		let gdelt = serde_json::from_str(
			r#"{"articles":[{"url":"https://a.test/n","title":"T","seendate":"20261204T120000Z","sourcecountry":""}]}"#,
		)
		.unwrap();
		assert_eq!(
			gdelt_articles(&gdelt, 5),
			vec![Hit {
				title: "T".into(),
				url: "https://a.test/n".into(),
				snippet: String::new(),
				date: "2026-12-04T12:00:00Z".into(),
			}]
		);
		assert!(gdelt_articles(&serde_json::json!({}), 5).is_empty());

		let feed = r#"<feed><entry><title>  Two
lines </title><id> http://arxiv.org/abs/1 </id><published>2024-01-08T16:01:36Z</published><summary>Sum.</summary></entry><entry><title>No id</title></entry></feed>"#;
		let found = arxiv_entries(feed, 5).unwrap();
		assert_eq!(found.len(), 1);
		assert_eq!(found[0].title, "Two lines");
		assert_eq!(found[0].url, "http://arxiv.org/abs/1");
		assert!(arxiv_entries("<feed><entry>", 5).is_err());

		assert_eq!(window(1), Some("d"));
		assert_eq!(window(400), None);
		assert_eq!(brave_window(30), Some("pm"));
		assert_eq!(cut("abcdefgh", 4), "abcd…");
	}

	/// Live smoke, run by hand, with no key:
	/// `cargo test --locked -- --ignored live_search_`
	#[tokio::test]
	#[ignore = "makes real network requests"]
	async fn live_search_without_a_key() {
		for backend in ["wikipedia", "arxiv", "duckduckgo"] {
			let mut call = args("wargame escalation language models");
			call.backend = Some(backend.to_string());
			call.limit = Some(3);
			let found = search_in(&call, &Endpoints::live(), &Keys::default())
				.await
				.unwrap_or_else(|error| format!("{backend}: {error}"));
			eprintln!("--- {backend}\n{found}");
		}
	}
}
