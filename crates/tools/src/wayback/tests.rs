use std::io::{Read, Write};
use std::sync::Arc;

use super::*;
use refinery_memory::{Origin, Store, TAKEN, install_for_tests, open_store, reset_for_tests};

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
	refinery_memory::MIGRATOR.run(&pool).await.unwrap();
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
