//! The page `web_fetch` reads and keeps: an HTTP fetch read as a page's title and text, or a
//! PDF a page at a time, kept as a source, and its copy served again within the day.

use std::{sync::LazyLock, time::Duration};

use rig::tool::{Tool, ToolContext, ToolExecutionError};
use scraper::{Html, Selector};
use serde::Deserialize;
use serde_json::{Value, json};
use url::Url;

use super::{collapse, normalize_text, parse_http_url, truncate};
use crate::loop_v1::memory::{NewSource, Origin, Stored, Unit, blocks, now, open_store};
use crate::loop_v1::tools::http::{self, CAP, is_binary, mime};

const DEFAULT_MAX_CHARS: usize = 24_000;
const MAX_CHARS: usize = 60_000;
/// A PDF is read whole up to this size, a page at a time.
const MAX_PDF_BYTES: usize = 16 * 1024 * 1024;
/// How long a fetched copy is served again before the site is asked anew.
pub const FRESH_FOR: Duration = Duration::from_secs(86_400);
/// How long a title is kept.
const TITLE_CHARS: usize = 300;
/// What a page is asked for.
const ACCEPT: &str = "text/html,application/xhtml+xml,application/pdf,application/json,text/plain;q=0.9,*/*;q=0.2";

/// What a page is read without.
const CHROME: &[&str] = &[
	"script", "style", "noscript", "template", "svg", "iframe", "nav", "header", "footer",
	"aside", "form", "button", "input", "select", "textarea", "canvas", "dialog",
];

#[derive(Debug, Clone, Deserialize)]
pub struct WebFetchArgs {
	pub url: String,
	#[serde(default)]
	pub max_chars: Option<usize>,
	/// `text` converts HTML; `raw` returns the decoded source.
	#[serde(default)]
	pub format: Option<String>,
	/// Ask the site again, though a copy fetched in the last day is stored.
	#[serde(default)]
	pub refresh: Option<bool>,
}

pub struct WebFetch;

impl Tool for WebFetch {
	const NAME: &'static str = "web_fetch";
	type Error = ToolExecutionError;
	type Args = WebFetchArgs;
	type Output = String;

	fn description(&self) -> String {
		"Fetch a URL and read it as text. What is read is kept as a dated source with a number, to cite as [S12]. A copy fetched in the last day is served again unless refresh is true."
			.to_string()
	}

	fn parameters(&self) -> Value {
		json!({"type":"object","required":["url"],"properties":{
			"url":{"type":"string","description":"Absolute http/https URL"},
			"max_chars":{"type":"integer","description":"Body cap (default 24000, max 60000)"},
			"format":{"type":"string","enum":["text","raw"],"description":"Default text; raw preserves markup"},
			"refresh":{"type":"boolean","description":"Ask the site again, though a copy fetched in the last day is stored"}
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

/// What came back, before it is read.
pub struct Fetched {
	pub final_url: String,
	pub status: u16,
	pub content_type: String,
	pub body: Vec<u8>,
	pub byte_truncated: bool,
	/// It came as a PDF, and is read a page at a time.
	pdf: bool,
}

/// A page as the tools read it.
pub enum Read {
	/// A page's title and its text.
	Text { title: String, text: String },
	/// A PDF, a page at a time.
	Pdf(Vec<Unit>),
}

impl Read {
	/// Its units.
	pub fn units(&self) -> Vec<Unit> {
		match self {
			Self::Text { text, .. } => blocks(text),
			Self::Pdf(pages) => pages.clone(),
		}
	}

	/// What an answer shows of it, cut to `max` characters.
	pub fn shown(&self, max: usize) -> (String, bool) {
		match self {
			Self::Text { text, .. } => truncate(text.clone(), max),
			Self::Pdf(pages) => truncate(
				with_page_marks(pages.iter().map(|page| page.text.as_str())),
				max,
			),
		}
	}

	/// What it is called: its title, or for a PDF what the URL says of it.
	pub fn title<'a>(&'a self, url: &'a str) -> &'a str {
		match self {
			Self::Text { title, .. } => shown_title(title, url),
			Self::Pdf(_) => shown_title("", url),
		}
	}

	/// Whether there is anything in it.
	pub fn is_empty(&self) -> bool {
		match self {
			Self::Text { text, .. } => text.is_empty(),
			Self::Pdf(pages) => pages.iter().all(|page| page.text.is_empty()),
		}
	}

	/// How many units it has, each after its kind.
	pub fn counted(&self) -> String {
		match self {
			Self::Text { .. } => String::new(),
			Self::Pdf(pages) => {
				format!("a PDF of {} page(s), kept a page at a time", pages.len())
			}
		}
	}
}

/// Fetch a URL. A PDF is the one binary that is read, whole.
pub async fn fetch(url: &Url) -> Result<Fetched, ToolExecutionError> {
	let sent = http::send(http::client()?.get(url.as_str()), ACCEPT).await?;
	let final_url = sent.final_url.clone();
	let status = sent.status;
	let content_type = sent.content_type.clone();
	// A PDF comes whole, and can be larger.
	let pdf = may_be_pdf(&content_type, url.path());
	if is_binary(&content_type) && !pdf {
		return Err(refused_binary(&content_type));
	}
	let cap = if pdf { MAX_PDF_BYTES } else { CAP };
	let answer = http::read(sent, cap).await?;
	// What was called a PDF and is not one is still not read.
	if pdf && !answer.body.starts_with(b"%PDF-") {
		return Err(refused_binary(&content_type));
	}
	Ok(Fetched {
		final_url,
		status,
		content_type,
		byte_truncated: answer.truncated,
		body: answer.body,
		pdf,
	})
}

/// Fetch a URL and read it: a page's title and text, or a PDF by page. Nothing is kept here.
pub async fn read(url: &Url) -> Result<(Fetched, Read), ToolExecutionError> {
	let page = fetch(url).await?;
	let read = decode(&page).await?;
	Ok((page, read))
}

/// Read what was fetched: a page's title and text, or a PDF by page.
pub async fn decode(page: &Fetched) -> Result<Read, ToolExecutionError> {
	if page.pdf {
		let extracted = pdf_extract::extract_text_from_mem_by_pages(&page.body)
			.map_err(|e| ToolExecutionError::other(format!("PDF extraction failed: {e}")))?;
		let pages = extracted
			.iter()
			.enumerate()
			.map(|(at, text)| Unit {
				label: format!("page {}", at + 1),
				text: normalize_text(text),
			})
			.collect();
		return Ok(Read::Pdf(pages));
	}
	let decoded = String::from_utf8_lossy(&page.body);
	let is_html = page.content_type.to_ascii_lowercase().contains("html")
		|| (page.content_type.is_empty() && page.body.starts_with(b"<"));
	let read = if is_html {
		let (title, html) = article(&decoded);
		let text = html2text::from_read(html.as_bytes(), 100)
			.map_err(|e| ToolExecutionError::other(format!("HTML conversion failed: {e}")))?;
		Read::Text {
			title,
			text: normalize_text(&text),
		}
	} else {
		Read::Text {
			title: String::new(),
			text: normalize_text(&decoded),
		}
	};
	Ok(read)
}

/// Whether what came is whole, and is an answer: a source is a snapshot, and one that was cut
/// short, or was not a success, would read as whole.
pub fn whole(page: &Fetched) -> bool {
	(200..300).contains(&page.status) && !page.byte_truncated
}

/// Keep what was read as a source, when a file is open. `None` when none is, or when it could
/// not be written: the answer goes on either way.
pub async fn keep(source: &NewSource<'_>) -> Option<i64> {
	open_store()?.put(source).await.ok()
}

/// The source a page makes, ready to keep.
pub fn source<'a>(
	requested: &'a str,
	page: &'a Fetched,
	origin: Origin,
	published_at: &'a str,
	path: &'a str,
	title: &'a str,
	units: Vec<Unit>,
) -> NewSource<'a> {
	NewSource {
		url: requested,
		final_url: &page.final_url,
		origin,
		published_at,
		path,
		title,
		content_type: &page.content_type,
		sha256: hex(&page.body),
		status: page.status,
		bytes: page.body.len() as u64,
		units,
	}
}

async fn web_fetch_exec(args: WebFetchArgs) -> Result<String, ToolExecutionError> {
	let url = parse_http_url(&args.url)?;
	let raw = args.format.as_deref().unwrap_or("text");
	if raw != "text" && raw != "raw" {
		return Err(ToolExecutionError::other("format must be `text` or `raw`"));
	}
	let max_chars = args
		.max_chars
		.unwrap_or(DEFAULT_MAX_CHARS)
		.clamp(1, MAX_CHARS);
	let store = open_store();

	// A copy fetched within the day is read again, unless the call asks the site anew.
	if raw == "text"
		&& !args.refresh.unwrap_or(false)
		&& let Some(store) = store.as_deref()
		&& let Ok(Some(stored)) = store.latest(url.as_str(), FRESH_FOR).await
	{
		return Ok(stored_answer(&stored, max_chars));
	}

	if raw == "raw" {
		// The source as it came is shown, and is not a source: nothing cites markup.
		let page = fetch(&url).await?;
		let (body, cut) = truncate(
			normalize_text(&String::from_utf8_lossy(&page.body)),
			max_chars,
		);
		let mut out = head(
			page.status,
			&page.final_url,
			&page.content_type,
			page.body.len(),
			cut || page.byte_truncated,
		);
		if let Some(refusal) = not_to_a_script(page.status) {
			out.push_str(refusal);
			out.push('\n');
		}
		out.push_str(&body);
		return Ok(out);
	}

	let (page, read) = read(&url).await?;
	let mut out = String::new();
	let kept = if whole(&page) && !read.is_empty() {
		let title = read.title(&page.final_url).to_string();
		keep(&source(
			url.as_str(),
			&page,
			Origin::Web,
			"",
			"",
			&title,
			read.units(),
		))
		.await
	} else {
		None
	};
	if let Some(id) = kept {
		let what = read.counted();
		out.push_str(&format!(
			"[S{id}] {} · fetched {}{} · cite it as [S{id}]\n",
			read.title(&page.final_url),
			now(),
			if what.is_empty() {
				String::new()
			} else {
				format!(" · {what}; source_open({id}, n) reads page n of it")
			}
		));
	}
	if let Some(refusal) = not_to_a_script(page.status) {
		out.push_str(refusal);
		out.push('\n');
	}
	let (body, cut) = read.shown(max_chars);
	out.insert_str(
		0,
		&head(
			page.status,
			&page.final_url,
			&page.content_type,
			page.body.len(),
			cut || page.byte_truncated,
		),
	);
	out.push_str(&body);
	Ok(out)
}

/// The answer from the copy of an earlier call: the same first line, then what was kept then.
fn stored_answer(stored: &Stored, max_chars: usize) -> String {
	let source = &stored.source;
	let read = if mime(&source.content_type).contains("pdf") {
		Read::Pdf(
			stored
				.units
				.iter()
				.map(|unit| Unit {
					label: unit.label.clone(),
					text: unit.text.clone(),
				})
				.collect(),
		)
	} else {
		Read::Text {
			title: source.title.clone(),
			text: stored.whole(),
		}
	};
	let (body, truncated) = read.shown(max_chars);
	let mut out = head(
		source.status as u16,
		&source.final_url,
		&source.content_type,
		source.bytes as usize,
		truncated,
	);
	out.push_str(&format!(
		"[S{}] {} · fetched {} · the copy fetched then, served again{} · cite it as [S{}]\n",
		source.id,
		read.title(&source.final_url),
		source.fetched_at,
		if read.counted().is_empty() {
			String::new()
		} else {
			format!(" · {}", read.counted())
		},
		source.id
	));
	out.push_str(&body);
	out
}

/// The first line of an answer.
fn head(
	status: u16,
	final_url: &str,
	content_type: &str,
	bytes: usize,
	truncated: bool,
) -> String {
	format!(
		"web_fetch: status={status} final_url={final_url} content_type={} bytes={bytes} truncated={truncated}\n",
		if content_type.is_empty() {
			"unknown"
		} else {
			content_type
		}
	)
}

/// The page without its chrome. Script, style, navigation, the header and footer, asides and
/// forms go first; then the article if there is one, else the main part, else the body.
fn article(html: &str) -> (String, String) {
	static TITLE: LazyLock<Selector> = LazyLock::new(|| Selector::parse("title").unwrap());
	static HEADING: LazyLock<Selector> = LazyLock::new(|| Selector::parse("h1").unwrap());
	static ARTICLE: LazyLock<Selector> = LazyLock::new(|| Selector::parse("article").unwrap());
	static MAIN: LazyLock<Selector> = LazyLock::new(|| Selector::parse("main").unwrap());
	static BODY: LazyLock<Selector> = LazyLock::new(|| Selector::parse("body").unwrap());

	let mut document = Html::parse_document(html);
	let words = |node: scraper::ElementRef<'_>| collapse(&node.text().collect::<String>());
	let title = document
		.select(&TITLE)
		.next()
		.map(words)
		.filter(|title| !title.is_empty())
		.or_else(|| document.select(&HEADING).next().map(words))
		.unwrap_or_default();
	// Collected first: a node taken out would end the walk early.
	let dropped: Vec<_> = document
		.tree
		.root()
		.descendants()
		.filter(|node| {
			node.value()
				.as_element()
				.is_some_and(|element| CHROME.contains(&element.name()))
		})
		.map(|node| node.id())
		.collect();
	for id in dropped {
		if let Some(mut node) = document.tree.get_mut(id) {
			node.detach();
		}
	}
	let html = document
		.select(&ARTICLE)
		.next()
		.or_else(|| document.select(&MAIN).next())
		.or_else(|| document.select(&BODY).next())
		.map(|node| node.inner_html())
		.unwrap_or_else(|| document.root_element().inner_html());
	(title.chars().take(TITLE_CHARS).collect(), html)
}

/// A PDF's pages, each with its number, as `pdf_read` writes them.
fn with_page_marks<'a>(pages: impl Iterator<Item = &'a str>) -> String {
	let mut out = String::new();
	for (at, text) in pages.enumerate() {
		out.push_str(&format!("\n\n--- Page {} ---\n{}", at + 1, text.trim()));
	}
	out.trim().to_string()
}

/// What a source is called when its page gave no title: the last of its path, else the URL.
fn shown_title<'a>(title: &'a str, url: &'a str) -> &'a str {
	if !title.is_empty() {
		return title;
	}
	let last = url.trim_end_matches('/').rsplit('/').next().unwrap_or("");
	if last.is_empty() || last.len() > 120 {
		url
	} else {
		last
	}
}

/// A status that means the site answers a browser and not a script.
fn not_to_a_script(status: u16) -> Option<&'static str> {
	match status {
		401 | 403 | 406 | 429 | 999 => Some(
			"[The site answers a browser and not a script. Save the page from a browser into the workspace, and add it to the library with library_add.]",
		),
		_ => None,
	}
}

fn refused_binary(content_type: &str) -> ToolExecutionError {
	ToolExecutionError::other(format!(
		"refusing binary response ({content_type}); a PDF is the only one read here"
	))
}

fn may_be_pdf(content_type: &str, path: &str) -> bool {
	let mime = mime(content_type);
	mime == "application/pdf"
		|| mime == "application/x-pdf"
		|| ((mime.is_empty() || mime.contains("octet-stream"))
			&& path.to_ascii_lowercase().ends_with(".pdf"))
}

pub fn hex(bytes: &[u8]) -> String {
	ring::digest::digest(&ring::digest::SHA256, bytes)
		.as_ref()
		.iter()
		.map(|byte| format!("{byte:02x}"))
		.collect()
}
#[cfg(test)]
mod tests {
	use std::sync::Arc;

	use super::*;
	use crate::loop_v1::memory::{Store, TAKEN, install_for_tests, reset_for_tests};

	/// Pages on this machine, each answered with the status, type and body given for it.
	fn site(pages: Vec<(u16, &'static str, &'static [u8])>) -> String {
		use std::io::{Read, Write};
		let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
		let url = format!("http://{}/plan", listener.local_addr().unwrap());
		std::thread::spawn(move || {
			for (count, stream) in listener.incoming().take(pages.len()).enumerate() {
				let mut stream = stream.unwrap();
				let mut buffer = [0; 2048];
				let _ = stream.read(&mut buffer);
				let (status, content_type, body) = pages[count];
				let reason = if status == 200 { "OK" } else { "Forbidden" };
				write!(
					stream,
					"HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
					body.len()
				)
				.unwrap();
				let _ = stream.write_all(body);
			}
		});
		url
	}

	fn ask(url: &str, refresh: bool) -> WebFetchArgs {
		WebFetchArgs {
			url: url.to_string(),
			max_chars: None,
			format: None,
			refresh: Some(refresh),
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

	const FIRST: &str = "<html><head><title>Collection plans</title></head><body><nav>Home</nav><main><p>A plan lists each discipline.</p></main></body></html>";
	const SECOND: &str = "<html><head><title>Collection plans</title></head><body><main><p>A different page altogether.</p></main></body></html>";
	const THIRD: &str = "<html><head><title>Collection plans</title></head><body><main><p>The third answer.</p></main></body></html>";

	#[tokio::test]
	#[allow(
		clippy::await_holding_lock,
		reason = "serializes test access to the one installed file"
	)]
	async fn a_page_is_kept_as_a_source_and_its_copy_is_served_within_the_day() {
		let _turn = TAKEN.lock().unwrap_or_else(|error| error.into_inner());
		let url = site(vec![
			(200, "text/html; charset=utf-8", FIRST.as_bytes()),
			(200, "text/html; charset=utf-8", SECOND.as_bytes()),
			(200, "text/html; charset=utf-8", THIRD.as_bytes()),
		]);

		// With no file open, the page is read and nothing is kept.
		reset_for_tests();
		let read = web_fetch_exec(ask(&url, false)).await.unwrap();
		assert!(
			read.starts_with("web_fetch: status=200 final_url="),
			"{read}"
		);
		assert!(read.ends_with("A plan lists each discipline."), "{read}");
		assert!(!read.contains("Home"), "the navigation is read: {read}");
		assert!(!read.contains("[S"), "{read}");

		// With one open the page is kept, and the next call reads the copy and not the site.
		let _pool = kept_store().await;
		let read = web_fetch_exec(ask(&url, false)).await.unwrap();
		assert!(read.contains("[S1] Collection plans · fetched "), "{read}");
		assert!(read.ends_with("A different page altogether."), "{read}");
		let again = web_fetch_exec(ask(&url, false)).await.unwrap();
		assert!(
			again.contains("the copy fetched then, served again"),
			"{again}"
		);
		assert!(again.contains("A different page altogether."), "{again}");
		assert!(
			!again.contains("The third answer"),
			"the site was asked again: {again}"
		);
		// A call that asks the site anew gets a fresh answer, and it is kept as a second source.
		let fresh = web_fetch_exec(ask(&url, true)).await.unwrap();
		assert!(fresh.contains("The third answer."), "{fresh}");
		assert!(fresh.contains("[S2] Collection plans"), "{fresh}");
		reset_for_tests();
	}

	#[tokio::test]
	#[allow(
		clippy::await_holding_lock,
		reason = "serializes test access to the one installed file"
	)]
	async fn a_pdf_is_read_a_page_at_a_time_and_kept_that_way() {
		use crate::loop_v1::tools::pdf::render_text_pdf;
		let _turn = TAKEN.lock().unwrap_or_else(|error| error.into_inner());
		let (bytes, ..) =
			render_text_pdf(&format!("Hello PDF\n{}", "line\n".repeat(55)), "Round trip")
				.unwrap();
		let pdf: &'static [u8] = Box::leak(bytes.into_boxed_slice());
		let url = site(vec![
			(200, "application/pdf", pdf),
			(200, "text/html", SECOND.as_bytes()),
		]);
		let _pool = kept_store().await;
		let read = web_fetch_exec(ask(&url, false)).await.unwrap();
		assert!(
			read.contains(
				"a PDF of 2 page(s), kept a page at a time; source_open(1, n) reads page n of it · cite it as [S1]",
			),
			"{read}"
		);
		assert!(read.contains("--- Page 1 ---\nHello PDF"), "{read}");
		assert!(read.contains("--- Page 2 ---"), "{read}");
		let again = web_fetch_exec(ask(&url, false)).await.unwrap();
		assert!(
			again.contains("the copy fetched then, served again"),
			"{again}"
		);
		assert!(again.contains("--- Page 2 ---"), "{again}");
		reset_for_tests();
	}

	#[tokio::test]
	#[allow(
		clippy::await_holding_lock,
		reason = "serializes test access to the one installed file"
	)]
	async fn what_is_not_a_pdf_is_refused_and_a_refusal_to_a_script_says_what_to_do() {
		// A fetch asks a file that is open for its copy, so it takes its turn as the tests that
		// install one do.
		let _turn = TAKEN.lock().unwrap_or_else(|error| error.into_inner());
		let zip = site(vec![(200, "application/zip", b"PK\x03\x04not a pdf")]);
		let refused = match web_fetch_exec(ask(&zip, false)).await {
			Ok(read) => panic!("the zip was read: {read}"),
			Err(error) => error.to_string(),
		};
		assert!(
			refused.contains("refusing binary response (application/zip)"),
			"{refused}"
		);

		let shy = site(vec![(
			403,
			"text/html",
			b"<html><body>Access denied</body></html>",
		)]);
		let read = web_fetch_exec(ask(&shy, false)).await.unwrap();
		assert!(read.starts_with("web_fetch: status=403 "), "{read}");
		assert!(
			read.contains("The site answers a browser and not a script"),
			"{read}"
		);
	}

	#[test]
	fn a_page_is_read_without_its_chrome() {
		let html = r#"<html><head><title>ISR &amp; plans — Notes</title><style>p{}</style></head>
<body><nav>Home Archive</nav><header><h1>Site</h1></header>
<main><p>First paragraph of the article.</p><script>alert(1)</script><p>Second paragraph.</p></main>
<aside>Related: other pages</aside><footer>(c) nobody</footer></body></html>"#;
		let (title, body) = article(html);
		assert_eq!(title, "ISR & plans — Notes");
		for gone in ["alert(1)", "Home Archive", "Related:", "(c) nobody", "Site"] {
			assert!(!body.contains(gone), "{gone}: {body}");
		}
		assert!(body.contains("First paragraph of the article."), "{body}");
		assert!(body.contains("Second paragraph."), "{body}");

		// With no article and no main, the body is the page; a missing title falls back to the heading.
		let (title, body) = article("<div><h1>Only heading</h1><p>Text.</p></div>");
		assert_eq!(title, "Only heading");
		assert!(body.contains("Text."), "{body}");
	}

	#[test]
	fn only_what_is_called_a_pdf_is_read_whole() {
		assert!(may_be_pdf("application/pdf", "/x"));
		assert!(may_be_pdf("Application/PDF; q=1", "/x"));
		assert!(may_be_pdf("application/octet-stream", "/a/b.PDF"));
		assert!(!may_be_pdf("application/zip", "/a/b.pdf"));
		assert!(!may_be_pdf("text/html", "/a.pdf"));
		assert_eq!(shown_title("", "https://a.test/docs/x.pdf"), "x.pdf");
		assert_eq!(shown_title("", "https://a.test/"), "a.test");
		assert_eq!(shown_title("Kept", "https://a.test/"), "Kept");
	}

	/// Live smoke, run by hand: `cargo test --locked -- --ignored live_page_is_kept`.
	/// It fetches `https://example.com/` into a file of its own, and reads the copy back.
	#[tokio::test]
	#[ignore = "makes a real HTTPS request"]
	#[allow(
		clippy::await_holding_lock,
		reason = "serializes test access to the one installed file"
	)]
	async fn live_page_is_kept_and_served_from_the_copy() {
		let _turn = TAKEN.lock().unwrap_or_else(|error| error.into_inner());
		let _pool = kept_store().await;
		let read = web_fetch_exec(ask("https://example.com/", false))
			.await
			.unwrap();
		assert!(read.contains("[S1] Example Domain"), "{read}");
		let again = web_fetch_exec(ask("https://example.com/", false))
			.await
			.unwrap();
		assert!(again.contains("served again"), "{again}");
		reset_for_tests();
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
