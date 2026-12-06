//! `web_search`: the web through several sources, each answer saying which one it came from.
//!
//! A hit is not a source. `web_fetch` makes it one, with a number to cite. Four of the sources
//! need no key; two add themselves when one is set in `[keys]`.
//!
//! One source a file, under this one: `duckduckgo`, `wikipedia`, `arxiv`, `gdelt`, `brave` and
//! `tavily`, with the shared `Backend`, `Endpoints` and `Hit` here.

use rig::tool::{Tool, ToolContext, ToolExecutionError};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::loop_v1::{dotenv::Keys, keys::keys, memory::now};

mod arxiv;
mod brave;
mod duckduckgo;
mod gdelt;
mod tavily;
mod wikipedia;

#[cfg(test)]
mod tests;

pub(crate) use gdelt::gdelt_hits;

use arxiv::arxiv;
use brave::brave;
use duckduckgo::duckduckgo;
use gdelt::gdelt;
use tavily::tavily;
use wikipedia::wikipedia;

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
fn cut(text: &str, max: usize) -> String {
	let mut cut: String = text.chars().take(max).collect();
	if cut.chars().count() < text.chars().count() {
		cut.push('…');
	}
	cut
}
