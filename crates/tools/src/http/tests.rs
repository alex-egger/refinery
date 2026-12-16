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

/// The hop leads back to the stand-in, on loopback, where following it would be answered. A port
/// that answers nothing would do for this test as well as the guard does: the connection's own
/// "refused" and the address in its URL are the two words it used to look for.
#[tokio::test]
async fn a_redirect_to_an_address_inward_is_refused() {
	let (base, _seen) = standin::serve(vec![
		standin::route("/x", 200, "text/plain", "reached over loopback"),
		standin::Route {
			path: "/go",
			status: 302,
			content_type: "text/plain",
			body: String::new(),
			location: Some("/x".to_string()),
			headers: Vec::new(),
		},
	]);
	// That the hop can be followed to an answer: this build's shared client has no guard.
	let followed = client()
		.unwrap()
		.get(format!("{base}/go"))
		.send()
		.await
		.expect("this build's client follows the hop");
	assert_eq!(followed.url().path(), "/x");

	let client = guarded(builder().unwrap()).build().unwrap();
	let error = client
		.get(format!("{base}/go"))
		.send()
		.await
		.expect_err("the guard refuses the hop");
	let said = because(&error);
	assert!(
		said.contains("is a loopback, private, link-local or reserved address"),
		"the guard's sentence, and not a connection that failed: {said}"
	);
	assert!(said.contains("127.0.0.1"), "{said}");
}

/// More hops than the shared client follows end in an error, and in no page: the limit is its
/// own, where the default would follow ten. It is the shared client that can be asked: a guarded
/// one refuses the first hop to a source on this machine, as the first half shows, so its own cap
/// is read against the public internet by the live test further down.
#[tokio::test]
async fn the_shared_client_follows_five_hops_and_a_guarded_one_refuses_the_first_inward() {
	const HOPS: [&str; 8] = [
		"/hop/0", "/hop/1", "/hop/2", "/hop/3", "/hop/4", "/hop/5", "/hop/6", "/hop/7",
	];
	let routes: Vec<standin::Route> = HOPS
		.iter()
		.enumerate()
		.map(|(index, path)| standin::Route {
			path,
			status: 302,
			content_type: "text/plain",
			body: String::new(),
			location: Some(format!("/hop/{}", index + 1)),
			headers: Vec::new(),
		})
		.collect();
	let (base, seen) = standin::serve(routes);
	let guarded_client = guarded(builder().unwrap()).build().unwrap();
	let error = guarded_client
		.get(format!("{base}/hop/0"))
		.send()
		.await
		.expect_err("the first hop is to this machine");
	let said = because(&error);
	assert!(
		said.contains("is a loopback, private, link-local or reserved address"),
		"{said}"
	);
	assert_eq!(seen.lock().unwrap().len(), 1, "no hop was followed");

	let error = client()
		.unwrap()
		.get(format!("{base}/hop/0"))
		.send()
		.await
		.expect_err("too many hops");
	assert!(
		error.is_redirect(),
		"the limit stopped it, and nothing else: {error}"
	);
	// The guarded attempt's one request, then the first request, the five hops followed and no
	// sixth: the stand-in counts them.
	let asked = seen.lock().unwrap().clone();
	assert_eq!(asked.len(), 1 + MAX_HOPS + 1, "{asked:?}");
	assert_eq!(
		asked
			.iter()
			.filter(|line| line.starts_with("GET /hop/0 "))
			.count(),
		2,
		"{asked:?}"
	);
	assert!(
		asked.last().unwrap().starts_with("GET /hop/5 "),
		"it stopped one hop further than it was allowed to go: {asked:?}"
	);
}

/// The client the tools share for a URL the model named is the guarded one wherever the build
/// guards it: built the way a release builds it, it refuses a name that points inward, and built
/// the way this build does, it reads it. What is checked is the composition and not a constant.
#[tokio::test]
async fn the_shared_client_of_a_model_named_url_is_guarded_the_way_a_release_builds_it() {
	let (base, _seen) = standin::serve(vec![standin::route("/x", 200, "text/plain", "ok")]);
	let port = Url::parse(&base).unwrap().port().unwrap();
	let url = format!("http://localhost:{port}/x");

	let release = public_client_build(true).expect("a guarded client is built");
	let error = release.get(&url).send().await.expect_err("a refusal");
	let said = because(&error);
	assert!(
		said.contains("is a loopback, private, link-local or reserved address")
			|| said.contains("answers with"),
		"the guard's own sentence: {said}"
	);
	assert!(said.contains("localhost"), "{said}");

	let this_build = public_client_build(false).expect("an unguarded client is built");
	let read = this_build
		.get(&url)
		.send()
		.await
		.expect("this build's client reads it");
	assert_eq!(read.status(), 200);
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
