use std::io::{Read, Write};
use std::sync::Arc;

use super::*;
use refinery_memory::{Store, TAKEN, install_for_tests, reset_for_tests};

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
	refinery_memory::MIGRATOR.run(&pool).await.unwrap();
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
		found.starts_with("feed_read: Coast Guard & acquisitions · RSS 2.0 · 3 item(s) · "),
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
