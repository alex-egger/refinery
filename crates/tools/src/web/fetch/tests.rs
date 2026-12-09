use std::sync::Arc;

use super::*;
use refinery_memory::{Store, TAKEN, install_for_tests, reset_for_tests};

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
	refinery_memory::MIGRATOR.run(&pool).await.unwrap();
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
	use crate::pdf::render_text_pdf;
	let _turn = TAKEN.lock().unwrap_or_else(|error| error.into_inner());
	let (bytes, ..) =
		render_text_pdf(&format!("Hello PDF\n{}", "line\n".repeat(55)), "Round trip").unwrap();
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
