//! Tests for `web_search`: every source's shape read from a local stand-in, what was asked of
//! each, and what the tool says when a call cannot be followed.

use std::io::{Read, Write};

use super::arxiv::arxiv_entries;
use super::brave::brave_window;
use super::duckduckgo::window;
use super::gdelt::gdelt_articles;
use super::*;
use url::Url;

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
		found.contains(
			"1. Maritime ISR — https://a.test/isr\n   published 2026-11-30 · Collection from the sea.\n"
		),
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
