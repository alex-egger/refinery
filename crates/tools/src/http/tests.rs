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
fn a_name_with_any_address_inward_is_refused_whole() {
	let public: SocketAddr = "8.8.8.8:80".parse().unwrap();
	let inward: SocketAddr = "127.0.0.1:80".parse().unwrap();
	assert!(vetted("a.test", vec![public]).is_ok());
	assert!(vetted("a.test", vec![public, public]).is_ok());
	let said = vetted("a.test", vec![public, inward]).unwrap_err();
	assert!(said.to_string().contains("refused"), "{said}");
	assert!(said.to_string().contains("127.0.0.1"), "{said}");
	let said = vetted("a.test", vec![]).unwrap_err();
	assert!(said.to_string().contains("no address"), "{said}");
}

#[test]
fn a_url_written_as_an_address_inward_is_refused_and_a_name_is_not_judged() {
	for raw in [
		"http://127.0.0.1:8080/admin",
		"http://10.0.0.1/",
		"http://192.168.1.1/",
		"http://169.254.169.254/latest/meta-data/",
		"http://[::1]/",
		"http://[::ffff:127.0.0.1]/",
	] {
		let said = refuse_private_literal(&Url::parse(raw).unwrap()).unwrap_err();
		assert!(said.to_string().contains("refused"), "{raw}: {said}");
	}
	for raw in [
		"https://example.com/x",
		"http://8.8.8.8/",
		"http://[2606:2800::1]/",
	] {
		assert!(
			refuse_private_literal(&Url::parse(raw).unwrap()).is_ok(),
			"{raw}"
		);
	}
}

#[tokio::test]
async fn a_redirect_to_an_address_inward_is_refused() {
	let (base, _seen) = standin::serve(vec![standin::Route {
		path: "/go",
		status: 302,
		content_type: "text/plain",
		body: String::new(),
		location: Some("http://127.0.0.1:9/".to_string()),
		headers: Vec::new(),
	}]);
	let client = guarded(builder().unwrap()).build().unwrap();
	let error = client
		.get(format!("{base}/go"))
		.send()
		.await
		.expect_err("a refusal");
	let said = because(&error);
	assert!(said.contains("refused"), "{said}");
	assert!(said.contains("127.0.0.1"), "{said}");
}

#[tokio::test]
async fn a_name_that_points_inward_is_refused_where_the_shared_client_reads_it() {
	let (base, _seen) = standin::serve(vec![standin::route("/x", 200, "text/plain", "ok")]);
	let port = Url::parse(&base).unwrap().port().unwrap();
	let url = Url::parse(&format!("http://localhost:{port}/x")).unwrap();
	// What this rests on: this machine resolves `localhost` to the loopback the stand-in is on.
	let read = get(&url, "text/plain", &[])
		.await
		.expect("the shared client reads it");
	assert_eq!(read.body, b"ok");
	let client = guarded(builder().unwrap()).build().unwrap();
	let error = client
		.get(url.as_str())
		.send()
		.await
		.expect_err("a refusal");
	let said = because(&error);
	assert!(said.contains("refused"), "{said}");
	assert!(said.contains("localhost"), "{said}");
}

/// Live smoke, run by hand: `cargo test --locked -- --ignored live_guarded_client`. The guard is
/// left out of this build, so this builds a guarded client of its own and reads a public page with
/// it: the resolver and the redirect policy are the ones that ship.
#[tokio::test]
#[ignore = "makes a real HTTPS request"]
async fn live_guarded_client_reads_a_public_page() {
	let client = guarded(builder().unwrap()).build().unwrap();
	let response = client
		.get("https://example.com/")
		.send()
		.await
		.expect("a public page");
	assert!(response.status().is_success(), "{}", response.status());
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

#[tokio::test]
async fn ask_refuses_a_failed_answer_in_the_hosts_words_and_keeps_a_success_whole() {
	let (base, _seen) = standin::serve(vec![
		standin::route("/gone", 404, "text/plain", "nothing here"),
		standin::route("/here", 200, "application/json", r#"{"a":1}"#),
	]);
	let gone = Url::parse(&format!("{base}/gone")).unwrap();
	let said = ask(&gone, "application/json", &[])
		.await
		.expect_err("a refusal");
	assert!(
		said.to_string()
			.contains("answered 404 (nothing is at this address)"),
		"{said}"
	);
	assert!(said.to_string().contains("nothing here"), "{said}");
	let here = Url::parse(&format!("{base}/here")).unwrap();
	let answer = ask(&here, "application/json", &[]).await.unwrap();
	assert_eq!(answer.body, br#"{"a":1}"#);
}
