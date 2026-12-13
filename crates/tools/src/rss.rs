//! `feed_read`: an RSS or Atom feed, each item kept as a source with its own date.
//!
//! A feed is how a site says what is new. Reading one keeps its items as they are in it. A
//! second read within the day finds each item again and does not keep it twice.

use refinery_base::Error;
use refinery_base::tool_impl;
use rig::tool::ToolExecutionError;
use serde::Deserialize;
use serde_json::json;
use url::Url;

use super::{
	dates, http,
	web::{self, FRESH_FOR, keep, parse_http_url},
	xml,
};
use refinery_memory::{NewSource, Origin, Unit, now, open_store};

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

tool_impl! {
	FeedRead {
		name: "feed_read",
		args: FeedReadArgs,
		description: "Read an RSS or Atom feed. Each item is kept as a dated source with its number, to cite as [S12]; its own publication date is kept with it.",
		parameters: json!({"type":"object","required":["url"],"properties":{
					"url":{"type":"string","description":"The feed's address, ending in .xml or served as RSS or Atom"},
					"limit":{"type":"integer","description":"The most items to return (default 20, max 100)"}
				}}),
		call: args => read_in(&args).await,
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
fn parse(xml: &str) -> Result<Feed, Error> {
	let top = xml.trim_start_matches('\u{feff}').trim_start();
	if !top.starts_with('<') {
		return Err("this is not a feed: it does not begin with a tag".into());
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
		return Err("this is not a feed: no <rss>, <rdf:RDF> or <feed> in it".into());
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
	let answer = http::public_get(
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
pub async fn read_in(args: &FeedReadArgs) -> Result<String, ToolExecutionError> {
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
	store: &refinery_memory::Store,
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
	store: Option<&refinery_memory::Store>,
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
mod tests;
