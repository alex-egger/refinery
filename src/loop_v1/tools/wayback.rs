//! The Wayback Machine: what a page was, and when it changed.
//!
//! A capture is a dated source like any other, kept with origin `wayback` and the time it was
//! taken as its date. `wayback_lookup` lists the captures there are.

use rig::tool::{Tool, ToolContext, ToolExecutionError};
use serde::Deserialize;
use serde_json::{Value, json};
use url::Url;

use super::{
	dates,
	diff::{DiffHunk, build_hunks, compute_line_diff},
	http,
	web::{self, Fetched, Read},
};
use crate::loop_v1::memory::Origin;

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
pub(crate) struct Wayback {
	/// With a trailing slash: `https://web.archive.org/web/`.
	pub replay: String,
	/// `https://web.archive.org/cdx/search/cdx`.
	pub index: String,
}

impl Wayback {
	pub(crate) fn live() -> Self {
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

impl Tool for WaybackFetch {
	const NAME: &'static str = "wayback_fetch";
	type Error = ToolExecutionError;
	type Args = WaybackFetchArgs;
	type Output = String;

	fn description(&self) -> String {
		"Read a page as the Wayback Machine captured it: the latest capture, the first, or one at a date. The capture is kept as a dated source, to cite as [S12]. With compare_with, the answer is the difference between two captures."
			.to_string()
	}

	fn parameters(&self) -> Value {
		json!({"type":"object","required":["url"],"properties":{
			"url":{"type":"string","description":"The page, as it is written today"},
			"at":{"type":"string","description":"latest (default), first, or a date such as 2024-01-02 or 20240102030405"},
			"compare_with":{"type":"string","description":"A second moment: the difference between the two captures is returned"},
			"max_chars":{"type":"integer","description":"The most characters to return (default 24000, max 60000)"}
		}})
	}

	async fn call(
		&self,
		_ctx: &mut ToolContext,
		args: Self::Args,
	) -> Result<String, Self::Error> {
		fetch_in(&args, &Wayback::live()).await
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

impl Tool for WaybackLookup {
	const NAME: &'static str = "wayback_lookup";
	type Error = ToolExecutionError;
	type Args = WaybackLookupArgs;
	type Output = String;

	fn description(&self) -> String {
		"List the captures the Wayback Machine holds of a page, or of the pages under a prefix with a `*`: when each was taken and what it holds. Read one with wayback_fetch at that time."
			.to_string()
	}

	fn parameters(&self) -> Value {
		json!({"type":"object","required":["target"],"properties":{
			"target":{"type":"string","description":"The page, or a prefix with a *: example.com/press/*"},
			"limit":{"type":"integer","description":"The most captures to return (default 25, max 200)"},
			"from":{"type":"string","description":"No capture before this date, such as 2024-01-02 or 2024"},
			"to":{"type":"string","description":"No capture after this date"}
		}})
	}

	async fn call(
		&self,
		_ctx: &mut ToolContext,
		args: Self::Args,
	) -> Result<String, Self::Error> {
		lookup_in(&args, &Wayback::live()).await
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
pub(crate) async fn fetch_in(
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
pub(crate) async fn lookup_in(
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
mod tests {
	use std::io::{Read, Write};
	use std::sync::Arc;

	use super::*;
	use crate::loop_v1::memory::{
		Origin, Store, TAKEN, install_for_tests, open_store, reset_for_tests,
	};

	const PAGE: &str = "<html><head><title>Press release</title></head><body><main><p>The service buys twelve hulls.</p><p>Delivery starts in 2027.</p></main></body></html>";
	const LATER: &str = "<html><head><title>Press release</title></head><body><main><p>The service buys fifteen hulls.</p><p>Delivery starts in 2027.</p><p>A second shipyard joins.</p></main></body></html>";

	/// The Wayback Machine on this machine. A capture is answered after a redirect to the
	/// moment it was taken: the second of January, or the third when that is asked for.
	fn machine() -> (Wayback, Arc<std::sync::atomic::AtomicUsize>) {
		let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
		let base = format!("http://{}", listener.local_addr().unwrap());
		let asked = Arc::new(std::sync::atomic::AtomicUsize::new(0));
		let counter = Arc::clone(&asked);
		std::thread::spawn(move || {
			for stream in listener.incoming().take(6) {
				let mut stream = stream.unwrap();
				let mut buffer = [0; 4096];
				let read = stream.read(&mut buffer).unwrap_or(0);
				let request = String::from_utf8_lossy(&buffer[..read]).into_owned();
				let path = request.split_whitespace().nth(1).unwrap_or("").to_string();
				counter.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
				let reply = if let Some(rest) = path.strip_prefix("/web/") {
					let (moment, inner) = rest.split_once("id_/").unwrap();
					let third = moment.starts_with("20240103");
					if moment.len() == 14 {
						(
							200,
							"text/html; charset=utf-8",
							if third { LATER } else { PAGE }.to_string(),
						)
					} else {
						(
							302,
							"text/html",
							format!(
								"http://{}/web/{}id_/{inner}",
								listener.local_addr().unwrap(),
								if third {
									"20240103000000"
								} else {
									"20240102030405"
								}
							),
						)
					}
				} else if path.starts_with("/cdx") {
					(
						200,
						"application/json",
						r#"[["timestamp","original","statuscode","mimetype","digest"],["20240102030405","https://a.test/press/","200","text/html","X1"],["20230101000000","https://a.test/press/","200","text/html","X0"]]"#
							.to_string(),
					)
				} else {
					(404, "text/plain", "nothing here".to_string())
				};
				let redirect = if reply.0 == 302 {
					format!("Location: {}\r\n", reply.2)
				} else {
					String::new()
				};
				write!(
					stream,
					"HTTP/1.1 {} X\r\nContent-Type: {}\r\n{redirect}Content-Length: {}\r\nConnection: close\r\n\r\n",
					reply.0,
					reply.1,
					reply.2.len()
				)
				.unwrap();
				let _ = stream.write_all(reply.2.as_bytes());
			}
		});
		(
			Wayback {
				replay: format!("{base}/web/"),
				index: format!("{base}/cdx"),
			},
			asked,
		)
	}

	fn fetch(url: &str, at: Option<&str>, compare_with: Option<&str>) -> WaybackFetchArgs {
		WaybackFetchArgs {
			url: url.to_string(),
			at: at.map(str::to_string),
			compare_with: compare_with.map(str::to_string),
			max_chars: None,
		}
	}

	async fn kept_store() -> sqlx::SqlitePool {
		let pool = sqlx::sqlite::SqlitePoolOptions::new()
			.max_connections(1)
			.connect("sqlite::memory:")
			.await
			.unwrap();
		crate::loop_v1::memory::MIGRATOR.run(&pool).await.unwrap();
		install_for_tests(Arc::new(Store::on(pool.clone(), "/work/app")));
		pool
	}

	#[tokio::test]
	#[allow(
		clippy::await_holding_lock,
		reason = "serializes test access to the one installed file"
	)]
	async fn a_capture_is_kept_with_the_time_it_was_taken() {
		let _turn = TAKEN.lock().unwrap_or_else(|error| error.into_inner());
		let (wayback, _) = machine();
		let _pool = kept_store().await;
		let read = fetch_in(&fetch("https://a.test/press/", None, None), &wayback)
			.await
			.unwrap();
		assert!(
			read.starts_with(
				"wayback_fetch: status=200 · https://a.test/press/ · captured 2024-01-02T03:04:05Z · from the Wayback Machine\n[S1] Press release · captured 2024-01-02T03:04:05Z · wayback · cite it as [S1]\n"
			),
			"{read}"
		);
		assert!(
			read.ends_with("The service buys twelve hulls.\n\nDelivery starts in 2027."),
			"{read}"
		);
		let stored = open_store().unwrap().by_id(1).await.unwrap().unwrap();
		assert_eq!(stored.source.origin, Origin::Wayback);
		assert_eq!(stored.source.published_at, "2024-01-02T03:04:05Z");
		assert_eq!(stored.source.url, "https://a.test/press/");
		assert!(
			stored
				.source
				.final_url
				.ends_with("/web/20240102030405id_/https://a.test/press/"),
			"{}",
			stored.source.final_url
		);
		reset_for_tests();
	}

	#[tokio::test]
	#[allow(
		clippy::await_holding_lock,
		reason = "serializes test access to the one installed file"
	)]
	async fn two_captures_are_kept_and_the_difference_between_them_is_returned() {
		let _turn = TAKEN.lock().unwrap_or_else(|error| error.into_inner());
		let (wayback, asked) = machine();
		let _pool = kept_store().await;
		let read = fetch_in(
			&fetch("https://a.test/press/", Some("first"), Some("2024-01-03")),
			&wayback,
		)
		.await
		.unwrap();
		assert!(
			read.contains("two captures, 2024-01-02T03:04:05Z and 2024-01-03T00:00:00Z"),
			"{read}"
		);
		assert!(
			read.contains("[S1] Press release · captured 2024-01-02T03:04:05Z"),
			"{read}"
		);
		assert!(
			read.contains("[S2] Press release · captured 2024-01-03T00:00:00Z"),
			"{read}"
		);
		assert!(
			// Three lines are new: the changed one, the blank line and the last one.
			read.contains("from the first to the second: +3 -1 line(s)"),
			"{read}"
		);
		assert!(
			read.contains("\n-The service buys twelve hulls.\n"),
			"{read}"
		);
		assert!(
			read.contains("\n+The service buys fifteen hulls.\n"),
			"{read}"
		);
		assert!(read.contains("\n+A second shipyard joins.\n"), "{read}");
		// The unchanged line is there as context.
		assert!(read.contains(" Delivery starts in 2027.\n"), "{read}");
		// `first` is a redirect and a page; a dated moment is answered at once.
		assert_eq!(asked.load(std::sync::atomic::Ordering::Relaxed), 3);
		reset_for_tests();
	}

	#[tokio::test]
	async fn the_index_lists_the_captures_there_are() {
		let (wayback, _) = machine();
		let lookup = WaybackLookupArgs {
			target: "a.test/press/*".to_string(),
			limit: Some(5),
			from: Some("2024".to_string()),
			to: None,
		};
		let found = lookup_in(&lookup, &wayback)
			.await
			.unwrap_or_else(|error| panic!("{error}"));
		assert_eq!(
			found,
			"wayback_lookup: 2 capture(s) · a.test/press/* · between 2023-01-01T00:00:00Z and 2024-01-02T03:04:05Z · from the Wayback Machine's index · read one with wayback_fetch at that time\n\
			 2024-01-02T03:04:05Z  text/html  https://a.test/press/\n\
			 2023-01-01T00:00:00Z  text/html  https://a.test/press/\n"
		);
	}

	#[test]
	fn moments_and_capture_times_are_read() {
		assert_eq!(moment(None).unwrap(), "2");
		assert_eq!(moment(Some(" latest ")).unwrap(), "2");
		assert_eq!(moment(Some("first")).unwrap(), "0");
		assert_eq!(
			moment(Some("2024-01-02T03:04:05Z")).unwrap(),
			"20240102030405"
		);
		assert_eq!(moment(Some("20240102")).unwrap(), "20240102000000");
		assert!(moment(Some("yesterday")).is_err());
		assert_eq!(
			capture_time(
				"https://web.archive.org/web/20240102030405id_/https://example.com/a?b=c"
			),
			Some("2024-01-02T03:04:05Z".to_string())
		);
		assert_eq!(capture_time("https://a.test/20240102030405"), None);
		assert!(
			captures_text(&serde_json::json!(["timestamp"]), "a.test", 5).starts_with(
				"wayback_lookup: 0 capture(s) · a.test · from the Wayback Machine's index"
			)
		);
	}

	/// Live smoke, run by hand: `cargo test --locked -- --ignored live_wayback`.
	#[tokio::test]
	#[ignore = "makes real network requests"]
	async fn live_wayback() {
		let found = lookup_in(
			&WaybackLookupArgs {
				target: "example.com".to_string(),
				limit: Some(3),
				from: None,
				to: None,
			},
			&Wayback::live(),
		)
		.await;
		eprintln!(
			"--- lookup\n{}",
			found.unwrap_or_else(|error| error.to_string())
		);
		let found = fetch_in(
			&fetch("https://example.com/", Some("2020-01-01"), None),
			&Wayback::live(),
		)
		.await;
		eprintln!(
			"--- fetch\n{}",
			found.unwrap_or_else(|error| error.to_string())
		);
	}
}
