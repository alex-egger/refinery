//! The Wayback Machine: what a page was, and when it changed.
//!
//! A capture is a dated source like any other, kept with origin `wayback` and the time it was
//! taken as its date. `wayback_lookup` lists the captures there are.

use refinery_base::tool_impl;
use rig::tool::ToolExecutionError;
use serde::Deserialize;
use serde_json::{Value, json};
use url::Url;

use super::{
	dates,
	diff::{DiffHunk, build_hunks, compute_line_diff},
	http,
	web::{self, Fetched, Read},
};
use refinery_memory::Origin;

const DEFAULT_MAX_CHARS: usize = 24_000;
const MAX_CHARS: usize = 60_000;
/// The most captures one lookup returns unless told more.
const DEFAULT_CAPTURES: usize = 25;
/// The most one lookup returns.
const MAX_CAPTURES: usize = 200;
/// Lines of context around a change in a comparison.
const CONTEXT: usize = 2;

/// Where the Wayback Machine is asked. The real one; a test gives its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wayback {
	/// With a trailing slash: `https://web.archive.org/web/`.
	pub replay: String,
	/// `https://web.archive.org/cdx/search/cdx`.
	pub index: String,
}

impl Wayback {
	pub fn live() -> Self {
		Self {
			replay: "https://web.archive.org/web/".to_string(),
			index: "https://web.archive.org/cdx/search/cdx".to_string(),
		}
	}
}

#[derive(Debug, Clone, Deserialize)]
pub struct WaybackFetchArgs {
	pub url: String,
	/// `latest` (the last capture), `first`, or a date such as `2024-01-02`.
	#[serde(default)]
	pub at: Option<String>,
	/// A second moment: the two captures are kept, and the answer is the difference between them.
	#[serde(default)]
	pub compare_with: Option<String>,
	/// The most characters to return: 24000 unless asked, 60000 at most.
	#[serde(default)]
	pub max_chars: Option<usize>,
}

pub struct WaybackFetch;

tool_impl! {
	WaybackFetch {
		name: "wayback_fetch",
		args: WaybackFetchArgs,
		description: "Read a page as the Wayback Machine captured it: the latest capture, the first, or one at a date. The capture is kept as a dated source, to cite as [S12]. With compare_with, the answer is the difference between two captures.",
		parameters: json!({"type":"object","required":["url"],"properties":{
					"url":{"type":"string","description":"The page, as it is written today"},
					"at":{"type":"string","description":"latest (default), first, or a date such as 2024-01-02 or 20240102030405"},
					"compare_with":{"type":"string","description":"A second moment: the difference between the two captures is returned"},
					"max_chars":{"type":"integer","description":"The most characters to return (default 24000, max 60000)"}
				}}),
		call: args => fetch_in(&args, &Wayback::live()).await,
	}
}

#[derive(Debug, Clone, Deserialize)]
pub struct WaybackLookupArgs {
	/// The page, or a prefix with a `*`: `example.com/press/*`.
	pub target: String,
	/// The most captures to return: 25 unless asked, never more than 200.
	#[serde(default)]
	pub limit: Option<usize>,
	/// No capture before this date.
	#[serde(default)]
	pub from: Option<String>,
	/// No capture after this date.
	#[serde(default)]
	pub to: Option<String>,
}

pub struct WaybackLookup;

tool_impl! {
	WaybackLookup {
		name: "wayback_lookup",
		args: WaybackLookupArgs,
		description: "List the captures the Wayback Machine holds of a page, or of the pages under a prefix with a `*`: when each was taken and what it holds. Read one with wayback_fetch at that time.",
		parameters: json!({"type":"object","required":["target"],"properties":{
					"target":{"type":"string","description":"The page, or a prefix with a *: example.com/press/*"},
					"limit":{"type":"integer","description":"The most captures to return (default 25, max 200)"},
					"from":{"type":"string","description":"No capture before this date, such as 2024-01-02 or 2024"},
					"to":{"type":"string","description":"No capture after this date"}
				}}),
		call: args => lookup_in(&args, &Wayback::live()).await,
	}
}

/// A moment as the Wayback Machine is asked for it: `2` is its latest capture and `0` its
/// first; a date is read into its fourteen digits.
fn moment(asked: Option<&str>) -> Result<String, ToolExecutionError> {
	match asked.map(str::trim).filter(|asked| !asked.is_empty()) {
		None | Some("latest") | Some("last") => Ok("2".to_string()),
		Some("first") | Some("earliest") => Ok("0".to_string()),
		Some(word) => dates::compact(word)
			.map(|iso| iso.replace(['-', ':', 'T', 'Z'], ""))
			.ok_or_else(|| {
				ToolExecutionError::other(format!(
					"`{word}` is not a moment: latest, first, or a date such as 2024-01-02"
				))
			}),
	}
}

/// One capture: what was read, and when it was taken.
struct Capture {
	page: Fetched,
	read: Read,
	/// When it was taken, as `2024-01-02T03:04:05Z`.
	at: String,
}

/// The time a capture was taken, from where its replay says it is:
/// `https://web.archive.org/web/20240102030405id_/https://example.com/`.
fn capture_time(replay: &str) -> Option<String> {
	let after = replay.find("/web/")? + 5;
	let digits: String = replay[after..]
		.chars()
		.take_while(|c| c.is_ascii_digit())
		.collect();
	dates::compact(&digits)
}

/// Read the capture of `url` nearest to `moment`. `id_` asks for the page as it was, without
/// the Wayback Machine's toolbar.
async fn capture(
	machine: &Wayback,
	url: &Url,
	moment: &str,
) -> Result<Capture, ToolExecutionError> {
	let replay = Url::parse(&format!("{}{moment}id_/{url}", machine.replay))
		.map_err(|e| ToolExecutionError::other(format!("invalid address: {e}")))?;
	let (page, read) = web::read(&replay).await?;
	if !web::whole(&page) {
		return Err(ToolExecutionError::other(format!(
			"the Wayback Machine has no capture of {url} to serve: it answered {}",
			page.status
		)));
	}
	let at = capture_time(&page.final_url).ok_or_else(|| {
		ToolExecutionError::other(
			"the Wayback Machine did not say when this capture was taken",
		)
	})?;
	Ok(Capture { page, read, at })
}

impl Capture {
	/// Keep it as a source, when a file is open.
	async fn keep(&self, requested: &str) -> Option<i64> {
		let title = self.read.title(&self.page.final_url).to_string();
		web::keep(&web::source(
			requested,
			&self.page,
			Origin::Wayback,
			&self.at,
			"",
			&title,
			self.read.units(),
		))
		.await
	}

	/// The line that names it once it is kept.
	fn named(&self, id: i64) -> String {
		format!(
			"[S{id}] {} · captured {} · wayback · cite it as [S{id}]",
			self.read.title(&self.page.final_url),
			self.at
		)
	}

	/// Its whole text, as lines.
	fn lines(&self) -> Vec<&str> {
		match &self.read {
			Read::Text { text, .. } => text.lines().collect(),
			Read::Pdf(pages) => pages.iter().map(|page| page.text.as_str()).collect(),
		}
	}
}

/// The tool's answer for one Wayback Machine, so a test can give its own.
pub async fn fetch_in(
	args: &WaybackFetchArgs,
	machine: &Wayback,
) -> Result<String, ToolExecutionError> {
	let url = web::parse_http_url(&args.url)?;
	let max_chars = args
		.max_chars
		.unwrap_or(DEFAULT_MAX_CHARS)
		.clamp(1, MAX_CHARS);
	let first = capture(machine, &url, &moment(args.at.as_deref())?).await?;
	if let Some(other) = args
		.compare_with
		.as_deref()
		.map(str::trim)
		.filter(|o| !o.is_empty())
	{
		let second = capture(machine, &url, &moment(Some(other))?).await?;
		return compared(&url, first, second, max_chars).await;
	}
	let mut out = format!(
		"wayback_fetch: status={} · {url} · captured {} · from the Wayback Machine\n",
		first.page.status, first.at
	);
	if let Some(id) = first.keep(url.as_str()).await {
		out.push_str(&first.named(id));
		out.push('\n');
	}
	let (body, _) = first.read.shown(max_chars);
	out.push_str(&body);
	Ok(out)
}

/// Two captures, kept, and the difference between them.
async fn compared(
	url: &Url,
	first: Capture,
	second: Capture,
	max_chars: usize,
) -> Result<String, ToolExecutionError> {
	let mut out = format!(
		"wayback_fetch: status={} · {url} · two captures, {} and {} · from the Wayback Machine\n",
		first.page.status, first.at, second.at
	);
	if let Some(id) = first.keep(url.as_str()).await {
		out.push_str(&first.named(id));
		out.push('\n');
	}
	if let Some(id) = second.keep(url.as_str()).await {
		out.push_str(&second.named(id));
		out.push('\n');
	}
	if first.at == second.at {
		out.push_str(&format!(
			"the same capture, taken {}: nothing changed between the two.\n",
			first.at
		));
		let (body, _) = second.read.shown(max_chars);
		out.push_str(&body);
		return Ok(out);
	}
	let (old, new) = (first.lines(), second.lines());
	let ops = compute_line_diff(&old, &new);
	let (hunks, added, removed) = build_hunks(&ops, CONTEXT);
	out.push_str(&format!(
		"from the first to the second: +{added} -{removed} line(s)\n"
	));
	let difference: String = hunks.iter().map(DiffHunk::render).collect();
	let (difference, cut) = web::truncate(difference, max_chars);
	out.push_str(&difference);
	if cut {
		out.push_str("\n[...the difference was cut; ask for more with max_chars]\n");
	}
	Ok(out)
}

/// The tool's answer for one Wayback Machine, so a test can give its own.
pub async fn lookup_in(
	args: &WaybackLookupArgs,
	machine: &Wayback,
) -> Result<String, ToolExecutionError> {
	let target = args.target.trim();
	if target.is_empty()
		|| target.chars().count() > 2_000
		|| target.chars().any(char::is_whitespace)
	{
		return Err(ToolExecutionError::other(
			"target is a page or a prefix with a `*`, such as example.com/press/*",
		));
	}
	let limit = args
		.limit
		.unwrap_or(DEFAULT_CAPTURES)
		.clamp(1, MAX_CAPTURES);
	let bound = |asked: Option<&str>| -> Result<Option<String>, ToolExecutionError> {
		match asked.map(str::trim).filter(|asked| !asked.is_empty()) {
			None => Ok(None),
			// A year, a month, a day or a moment: what the index takes.
			Some(word)
				if matches!(word.len(), 4 | 6 | 8 | 14)
					&& word.chars().all(|c| c.is_ascii_digit()) =>
			{
				Ok(Some(word.to_string()))
			}
			Some(word) => Err(ToolExecutionError::other(format!(
				"`{word}` is not a date: 2024, 202401, 20240102 or 20240102030405"
			))),
		}
	};
	let mut url = Url::parse(&machine.index)
		.map_err(|e| ToolExecutionError::other(format!("invalid address: {e}")))?;
	{
		let mut query = url.query_pairs_mut();
		query
			.append_pair("url", target)
			.append_pair("output", "json")
			.append_pair("limit", &limit.to_string())
			.append_pair("fl", "timestamp,original,statuscode,mimetype,digest")
			.append_pair("filter", "statuscode:200")
			// Only captures that differ from the one before are listed.
			.append_pair("collapse", "digest");
		if let Some(from) = bound(args.from.as_deref())? {
			query.append_pair("from", &from);
		}
		if let Some(to) = bound(args.to.as_deref())? {
			query.append_pair("to", &to);
		}
	}
	let answer = http::get(&url, "application/json", &[]).await?;
	if !answer.ok() {
		return Err(http::refused(&answer));
	}
	// The index answers nothing at all when it holds no capture.
	if http::first_words(&answer.body, 1).is_empty() {
		return Ok(format!(
			"wayback_lookup: no capture of {target} in the index.\n"
		));
	}
	Ok(captures_text(&http::json(&answer)?, target, limit))
}

fn captures_text(found: &Value, target: &str, limit: usize) -> String {
	// The first row names the columns; the rest are captures, newest first.
	let Some(rows) = found.as_array() else {
		return "wayback_lookup: the index's answer was not a list.\n".to_string();
	};
	let captures: Vec<(String, String, String)> = rows
		.iter()
		.skip(1)
		.filter_map(|row| {
			let row = row.as_array()?;
			Some((
				dates::compact(row.first()?.as_str()?).unwrap_or_default(),
				row.get(3)?.as_str().unwrap_or("").to_string(),
				row.get(1)?.as_str().unwrap_or("").to_string(),
			))
		})
		.take(limit)
		.filter(|(at, ..)| !at.is_empty())
		.collect();
	let mut out = format!("wayback_lookup: {} capture(s) · {target}", captures.len());
	if let (Some(first), Some(last)) = (captures.first(), captures.last()) {
		out.push_str(&format!(" · between {} and {}", last.0, first.0));
	}
	out.push_str(
		" · from the Wayback Machine's index · read one with wayback_fetch at that time\n",
	);
	for (at, kind, original) in &captures {
		out.push_str(&format!("{at}  {kind}  {original}\n"));
	}
	out
}

#[cfg(test)]
mod tests;
