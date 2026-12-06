//! `feed_read`: an RSS or Atom feed, each item kept as a source with its own date.
//!
//! A feed is how a site says what is new. Reading one keeps its items as they are in it. A
//! second read within the day finds each item again and does not keep it twice.

use rig::tool::{Tool, ToolContext, ToolExecutionError};
use serde::Deserialize;
use serde_json::{Value, json};
use url::Url;

use super::{
	dates, http,
	web::{self, FRESH_FOR, keep, parse_http_url},
	xml,
};
use crate::loop_v1::memory::{NewSource, Origin, Unit, now, open_store};

/// The most items one read returns unless told more.
const DEFAULT_ITEMS: usize = 20;
/// The most one read returns.
const MAX_ITEMS: usize = 100;
/// The most characters of an item that are kept.
const KEPT: usize = 20_000;
/// The most characters of an item that are shown.
const SHOWN: usize = 400;

#[derive(Debug, Clone, Deserialize)]
pub struct FeedReadArgs {
	pub url: String,
	/// The most items to return: 20 unless asked, never more than 100.
	#[serde(default)]
	pub limit: Option<usize>,
}

pub struct FeedRead;

impl Tool for FeedRead {
	const NAME: &'static str = "feed_read";
	type Error = ToolExecutionError;
	type Args = FeedReadArgs;
	type Output = String;

	fn description(&self) -> String {
		"Read an RSS or Atom feed. Each item is kept as a dated source with its number, to cite as [S12]; its own publication date is kept with it."
			.to_string()
	}

	fn parameters(&self) -> Value {
		json!({"type":"object","required":["url"],"properties":{
			"url":{"type":"string","description":"The feed's address, ending in .xml or served as RSS or Atom"},
			"limit":{"type":"integer","description":"The most items to return (default 20, max 100)"}
		}})
	}

	async fn call(
		&self,
		_ctx: &mut ToolContext,
		args: Self::Args,
	) -> Result<String, Self::Error> {
		read_in(&args).await
	}
}

/// One item of a feed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Item {
	pub(super) title: String,
	/// Where it points, when it points somewhere.
	pub(super) link: Option<String>,
	pub(super) text: String,
	/// When it was published, as the feed says it, in one form.
	pub(super) at: String,
}

/// A feed and its items, whichever kind wrote them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Feed {
	pub(super) kind: &'static str,
	pub(super) title: String,
	pub(super) items: Vec<Item>,
}

/// A feed as RSS 2.0, RSS 1.0 or Atom writes it.
fn parse(xml: &str) -> Result<Feed, String> {
	let top = xml.trim_start_matches('\u{feff}').trim_start();
	if !top.starts_with('<') {
		return Err("this is not a feed: it does not begin with a tag".to_string());
	}
	let (kind, names, entry): (&str, &[&str], &str) = if top.contains("<rss") {
		(
			"RSS 2.0",
			&["title", "link", "description", "pubDate", "guid"],
			"item",
		)
	} else if top.contains("<rdf:RDF") {
		(
			"RSS 1.0",
			&["title", "link", "description", "dc:date"],
			"item",
		)
	} else if top.contains("<feed") {
		(
			"Atom",
			&[
				"title",
				"link",
				"summary",
				"content",
				"published",
				"updated",
				"id",
			],
			"entry",
		)
	} else {
		return Err("this is not a feed: no <rss>, <rdf:RDF> or <feed> in it".to_string());
	};
	let channel = xml::children(xml, "channel", &["title"])?
		.into_iter()
		.next()
		.or_else(|| {
			xml::children(xml, "feed", &["title"])
				.ok()?
				.into_iter()
				.next()
		});
	let title = channel
		.as_ref()
		.map(|found| xml::one_line(&[found.text("title").to_string()]))
		.filter(|title| !title.is_empty())
		.unwrap_or_else(|| "A feed".to_string());
	let items = xml::children(xml, entry, names)?
		.into_iter()
		.map(|found| {
			let link = if kind == "Atom" {
				// The page the entry is on: the link marked `alternate`, else the first link.
				found
					.child("link", "rel", "alternate")
					.or_else(|| found.first("link"))
					.and_then(|(_, _, attributes)| xml::among(attributes, "href"))
					.map(str::to_string)
			} else {
				let link = found.text("link").trim().to_string();
				let guid = found.text("guid").trim().to_string();
				if link.starts_with("http") {
					Some(link)
				} else if guid.starts_with("http") {
					Some(guid)
				} else {
					None
				}
			};
			Item {
				title: xml::one_line(&[found.text("title").to_string()]),
				link: link.filter(|link| link.starts_with("http")),
				text: xml::without_markup(
					&[
						found.text("description").to_string(),
						found.text("summary").to_string(),
						found.text("content").to_string(),
					]
					.join(" "),
				),
				at: [
					found.text("pubDate"),
					found.text("dc:date"),
					found.text("published"),
					found.text("updated"),
				]
				.into_iter()
				.find_map(dates::any)
				.unwrap_or_default(),
			}
		})
		.collect();
	Ok(Feed { kind, title, items })
}

/// The feed at `address`, fetched and parsed, with nothing kept: `feed_read` keeps its items in
/// `answer_text`, and `watch` keeps only the ones it has not seen.
pub(super) async fn parse_feed(address: &Url) -> Result<Feed, ToolExecutionError> {
	let answer = http::get(
		address,
		"application/rss+xml, application/atom+xml, application/xml;q=0.9, text/xml;q=0.8, \
		 */*;q=0.5",
		&[],
	)
	.await?;
	if !answer.ok() {
		return Err(http::refused(&answer));
	}
	parse(&String::from_utf8_lossy(&answer.body)).map_err(|error| {
		ToolExecutionError::other(format!(
			"{} is not a feed: {error}",
			address.host_str().unwrap_or("")
		))
	})
}

/// The tool's answer, for the feed at `address`.
pub(crate) async fn read_in(args: &FeedReadArgs) -> Result<String, ToolExecutionError> {
	let url = parse_http_url(&args.url)?;
	let limit = args.limit.unwrap_or(DEFAULT_ITEMS).clamp(1, MAX_ITEMS);
	let feed = parse_feed(&url).await?;
	let store = open_store();
	Ok(answer_text(&feed, &url, limit, store.as_deref()).await)
}

/// How an item stands in the file: kept now, kept by an earlier read, or not kept.
pub(super) enum Kept {
	Now(i64),
	Already(i64),
	None,
}

/// Keep an item, unless a read within the day kept it.
pub(super) async fn keep_item(
	store: &crate::loop_v1::memory::Store,
	feed: &Url,
	link: &str,
	item: &Item,
) -> Kept {
	if let Ok(Some(stored)) = store.latest(link, FRESH_FOR).await {
		return Kept::Already(stored.source.id);
	}
	let text: String = item.text.chars().take(KEPT).collect();
	let source = NewSource {
		url: link,
		final_url: link,
		origin: Origin::Feed,
		published_at: &item.at,
		path: "",
		title: &item.title,
		content_type: "text/plain",
		// What makes the item itself: a second read keeps the same one.
		sha256: web::hex(format!("{feed}\n{}\n{}", item.title, item.at).as_bytes()),
		status: 200,
		bytes: text.chars().count() as u64,
		units: vec![Unit {
			label: "item".to_string(),
			text,
		}],
	};
	match keep(&source).await {
		Some(id) => Kept::Now(id),
		None => Kept::None,
	}
}

async fn answer_text(
	feed: &Feed,
	url: &Url,
	limit: usize,
	store: Option<&crate::loop_v1::memory::Store>,
) -> String {
	let mut out = format!(
		"feed_read: {} · {} · {} item(s) · {url} · read {}",
		feed.title,
		feed.kind,
		feed.items.len().min(limit),
		now()
	);
	out.push_str(match store {
		Some(_) => " · each kept as a source, to cite by its number\n",
		None => " · nothing is kept: no memory file is open in this run\n",
	});
	for (at, item) in feed.items.iter().take(limit).enumerate() {
		// An item that points nowhere is named by its place in the feed.
		let link = item
			.link
			.clone()
			.unwrap_or_else(|| format!("{url}#item-{}", at + 1));
		let kept = match store {
			Some(store) => keep_item(store, url, &link, item).await,
			None => Kept::None,
		};
		if let Kept::Now(id) | Kept::Already(id) = &kept {
			out.push_str(&format!("[S{id}] "));
		}
		out.push_str(&item.title);
		out.push_str(&format!(" · {link}"));
		if item.at.is_empty() {
			out.push_str(" · no date in the feed");
		} else {
			out.push_str(&format!(" · published {}", item.at));
		}
		if matches!(kept, Kept::Already(_)) {
			out.push_str(" · kept before");
		}
		out.push('\n');
		if !item.text.is_empty() {
			out.push_str(&format!("   {}\n", cut(&item.text, SHOWN)));
		}
	}
	out
}

fn cut(text: &str, max: usize) -> String {
	let mut cut: String = text.chars().take(max).collect();
	if cut.chars().count() < text.chars().count() {
		cut.push('…');
	}
	cut
}

#[cfg(test)]
mod tests {
	use std::io::{Read, Write};
	use std::sync::Arc;

	use super::*;
	use crate::loop_v1::memory::{Store, TAKEN, install_for_tests, reset_for_tests};

	const RSS: &str = r#"<?xml version="1.0"?><rss version="2.0"><channel>
<title>Coast Guard &amp; acquisitions</title><link>https://a.test/</link><description>Items about cutters</description>
<item><title>Cutter contract awarded</title><link>https://a.test/cutter</link><description><![CDATA[The service awards <b>12 hulls</b> to a yard. &amp; more.]]></description><pubDate>Mon, 01 Dec 2026 10:00:00 GMT</pubDate></item>
<item><title>Only a title</title></item>
<item><title>By guid</title><guid isPermaLink="false">https://a.test/by-guid</guid><pubDate>Tue, 02 Dec 2026 11:00:00 +0100</pubDate></item>
</channel></rss>"#;

	const ATOM: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<feed xmlns="http://www.w3.org/2005/Atom"><title>Reports</title>
<entry><title>First</title><link rel="self" href="https://a.test/1?self"/><link rel="alternate" href="https://a.test/1"/>
<updated>2026-12-01T09:30:00Z</updated><summary type="html">&lt;p&gt;A summary &lt;i&gt;with&lt;/i&gt; markup.&lt;/p&gt;</summary></entry>
<entry><title>Undated</title><id>tag:a.test,2026:2</id><content>Body only.</content></entry></feed>"#;

	/// The feed at `/rss` and the one at `/atom`, on this machine.
	fn feeds() -> String {
		let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
		let base = format!("http://{}", listener.local_addr().unwrap());
		std::thread::spawn(move || {
			for stream in listener.incoming().take(2) {
				let mut stream = stream.unwrap();
				let mut buffer = [0; 2048];
				let read = stream.read(&mut buffer).unwrap_or(0);
				let path = String::from_utf8_lossy(&buffer[..read])
					.split_whitespace()
					.nth(1)
					.unwrap_or("")
					.to_string();
				let (kind, body) = match path.as_str() {
					"/rss" => ("application/rss+xml", RSS),
					_ => ("application/atom+xml; charset=utf-8", ATOM),
				};
				write!(
					stream,
					"HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
					body.len()
				)
				.unwrap();
			}
		});
		base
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

	fn read(url: &str) -> FeedReadArgs {
		FeedReadArgs {
			url: url.to_string(),
			limit: None,
		}
	}

	#[test]
	fn each_kind_of_feed_is_read() {
		let rss = parse(RSS).unwrap();
		assert_eq!(
			(rss.kind, rss.title.as_str()),
			("RSS 2.0", "Coast Guard & acquisitions")
		);
		assert_eq!(rss.items[0].title, "Cutter contract awarded");
		assert_eq!(rss.items[0].link.as_deref(), Some("https://a.test/cutter"));
		assert_eq!(
			rss.items[0].text,
			"The service awards 12 hulls to a yard. & more."
		);
		assert_eq!(rss.items[0].at, "2026-12-01T10:00:00Z");
		assert_eq!(rss.items[1].link, None);
		assert_eq!(rss.items[1].at, "");
		// An item with no link is known by its guid, and a date with an offset is read.
		assert_eq!(rss.items[2].link.as_deref(), Some("https://a.test/by-guid"));
		assert_eq!(rss.items[2].at, "2026-12-02T10:00:00Z");

		let atom = parse(ATOM).unwrap();
		assert_eq!((atom.kind, atom.title.as_str()), ("Atom", "Reports"));
		assert_eq!(
			atom.items[0].link.as_deref(),
			Some("https://a.test/1"),
			"the alternate link, not the self one"
		);
		assert_eq!(atom.items[0].text, "A summary with markup.");
		assert_eq!(atom.items[0].at, "2026-12-01T09:30:00Z");
		assert_eq!(
			atom.items[1].link, None,
			"an id that is not an address points nowhere"
		);
		assert_eq!(atom.items[1].text, "Body only.");

		assert!(parse("<html><body>Not a feed</body></html>").is_err());
		assert!(parse("").is_err());
	}

	#[tokio::test]
	#[allow(
		clippy::await_holding_lock,
		reason = "serializes test access to the one installed file"
	)]
	async fn with_no_file_open_a_feed_is_read_and_nothing_is_kept() {
		let _turn = TAKEN.lock().unwrap_or_else(|error| error.into_inner());
		reset_for_tests();
		let base = feeds();
		let found = read_in(&read(&format!("{base}/rss"))).await.unwrap();
		assert!(
			found
				.starts_with("feed_read: Coast Guard & acquisitions · RSS 2.0 · 3 item(s) · "),
			"{found}"
		);
		assert!(
			found.contains(" · nothing is kept: no memory file is open in this run\n"),
			"{found}"
		);
		assert!(
			found.contains("Cutter contract awarded · https://a.test/cutter · published 2026-12-01T10:00:00Z\n   The service awards 12 hulls to a yard. & more.\n"),
			"{found}"
		);
		assert!(
			found.contains("Only a title · http://127.0.0.1:")
				&& found.contains("#item-2 · no date in the feed\n"),
			"{found}"
		);
		assert!(!found.contains("[S"), "{found}");
		reset_for_tests();
	}

	#[tokio::test]
	#[allow(
		clippy::await_holding_lock,
		reason = "serializes test access to the one installed file"
	)]
	async fn each_item_is_kept_once_however_often_the_feed_is_read() {
		let _turn = TAKEN.lock().unwrap_or_else(|error| error.into_inner());
		let base = feeds();
		let _pool = kept_store().await;
		let url = format!("{base}/atom");
		let first = read_in(&read(&url)).await.unwrap();
		assert!(
			first.contains(" · each kept as a source, to cite by its number\n"),
			"{first}"
		);
		assert!(
			first.contains("[S1] First · https://a.test/1 · published 2026-12-01T09:30:00Z\n   A summary with markup.\n"),
			"{first}"
		);
		assert!(first.contains("[S2] Undated · "), "{first}");
		assert!(!first.contains("kept before"), "{first}");
		// The second read finds both again, and keeps neither again.
		let second = read_in(&read(&url)).await.unwrap();
		assert_eq!(second.matches("kept before").count(), 2, "{second}");
		assert_eq!(second.matches("[S").count(), 2, "{second}");
		let stored = open_store().unwrap().by_id(1).await.unwrap().unwrap();
		assert_eq!(stored.source.origin, Origin::Feed);
		assert_eq!(stored.source.published_at, "2026-12-01T09:30:00Z");
		assert_eq!(stored.units[0].text, "A summary with markup.");
		assert_eq!(open_store().unwrap().count().await.unwrap(), 2);
		reset_for_tests();
	}

	#[tokio::test]
	async fn what_is_not_a_feed_says_so() {
		let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
		let url = format!("http://{}/page", listener.local_addr().unwrap());
		std::thread::spawn(move || {
			for stream in listener.incoming().take(2) {
				let mut stream = stream.unwrap();
				let mut buffer = [0; 2048];
				let _ = stream.read(&mut buffer);
				let _ = stream.write_all(
					b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 26\r\nConnection: close\r\n\r\n<html><body>Page</body></html>",
				);
			}
		});
		let said = match read_in(&read(&url)).await {
			Ok(found) => panic!("the call was followed: {found}"),
			Err(error) => error.to_string(),
		};
		assert!(said.contains("is not a feed: no <rss>"), "{said}");
		let said = match read_in(&read("file:///etc/passwd")).await {
			Ok(found) => panic!("the call was followed: {found}"),
			Err(error) => error.to_string(),
		};
		assert!(said.contains("only http/https URLs are allowed"), "{said}");
	}

	/// Live smoke, run by hand: `cargo test --locked -- --ignored live_feed`.
	#[tokio::test]
	#[ignore = "makes real network requests"]
	async fn live_feed() {
		let found = read_in(&FeedReadArgs {
			url: "https://feeds.bbci.co.uk/news/world/rss.xml".to_string(),
			limit: Some(3),
		})
		.await;
		eprintln!("{}", found.unwrap_or_else(|error| error.to_string()));
	}
}
