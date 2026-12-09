use super::*;

fn response(status: u16, headers: &[(&str, &str)]) -> reqwest::Response {
	let mut builder = ::http::Response::builder().status(status);
	for (name, value) in headers {
		builder = builder.header(*name, *value);
	}
	reqwest::Response::from(builder.body(String::new()).unwrap())
}

#[test]
fn urls_give_a_lookup_host_and_cookie_headers_are_redacted() {
	let (host, port) = host_and_port(&Url::parse("https://example.com/a?b").unwrap()).unwrap();
	assert_eq!((host.as_str(), port), ("example.com", 443));
	let (host, port) =
		host_and_port(&Url::parse("http://[2606:2800::1]:8080/").unwrap()).unwrap();
	assert_eq!((host.as_str(), port), ("[2606:2800::1]", 8080));
	let (host, port) = host_and_port(&Url::parse("http://93.184.215.14/").unwrap()).unwrap();
	assert_eq!((host.as_str(), port), ("93.184.215.14", 80));
	let lines = headers_of(&response(
		301,
		&[
			("location", "https://example.com/"),
			("set-cookie", "sid=secret; Path=/"),
			("x-cache", "HIT"),
		],
	));
	assert_eq!(
		lines,
		[
			"location: https://example.com/",
			"set-cookie: [redacted, 1 header(s)]",
			"x-cache: HIT",
		]
	);
}

#[tokio::test]
async fn the_pinned_resolver_answers_only_a_vetted_name() {
	use reqwest::dns::Resolve;
	let pinned = Pinned::default();
	pinned.vet("example.com", vec!["93.184.215.14:443".parse().unwrap()]);
	let answer: Vec<SocketAddr> = pinned
		.resolve("example.com".parse::<reqwest::dns::Name>().unwrap())
		.await
		.unwrap()
		.collect();
	assert_eq!(answer, vec!["93.184.215.14:443".parse().unwrap()]);
	let refused = pinned
		.resolve("other.com".parse::<reqwest::dns::Name>().unwrap())
		.await;
	assert!(refused.is_err());
}
