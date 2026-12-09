use super::*;

#[tokio::test]
async fn a_daily_list_is_read_once_and_a_failed_read_is_not_kept() {
	let (base, seen) = standin::serve(vec![
		standin::route(
			"/list",
			200,
			"application/json",
			r#"{"vulnerabilities":[]}"#,
		),
		standin::route("/list-busy", 503, "text/plain", "later"),
	]);
	let list = Url::parse(&format!("{base}/list")).unwrap();
	let first = daily(&list, "application/json", CAP, Duration::from_secs(60))
		.await
		.unwrap();
	let again = daily(&list, "application/json", CAP, Duration::from_secs(60))
		.await
		.unwrap();
	assert_eq!(first, again);
	assert_eq!(
		seen.lock().unwrap().len(),
		1,
		"the second read is of the copy"
	);

	let busy = Url::parse(&format!("{base}/list-busy")).unwrap();
	for _ in 0..2 {
		let said = daily(&busy, "application/json", CAP, Duration::from_secs(60))
			.await
			.expect_err("a refusal");
		assert!(said.to_string().contains("answered 503"), "{said}");
	}
	assert_eq!(
		seen.lock().unwrap().len(),
		3,
		"a failed read is asked again"
	);
}

#[test]
fn a_type_is_read_without_its_parameters() {
	assert_eq!(mime("Text/HTML; charset=utf-8"), "text/html");
	assert_eq!(mime(""), "");
	assert!(is_binary("application/zip"));
	assert!(!is_binary("application/json; charset=utf-8"));
	assert!(!is_binary("application/rss+xml"));
	assert!(!is_binary(""));
}

#[test]
fn the_first_words_are_one_cut_line() {
	assert_eq!(
		first_words(b"  <html>\n <body>no</body>  ", 200),
		"<html> <body>no</body>"
	);
	assert_eq!(first_words("ééééé".as_bytes(), 3), "ééé…");
	assert_eq!(first_words(b"\xff\xfe broken", 40), "�� broken");
}

#[test]
fn a_refusal_names_the_host_and_status_and_never_a_key() {
	let answer = Answer {
		status: 401,
		final_url: "https://api.test/v1/x?x-api-key=SECRET123".to_string(),
		content_type: "application/json".to_string(),
		body: b"{\"message\":\"Invalid key SECRET123\"}".to_vec(),
		truncated: false,
	};
	let said = refused(&answer).to_string();
	assert!(
		said.starts_with("api.test answered 401 (a key may be missing"),
		"{said}"
	);
	// The body is shown as the source sent it; the query is not repeated.
	assert!(!said.contains("x-api-key"), "{said}");
}
