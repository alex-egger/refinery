//! The guarded client as it ships. A test of the tools themselves leaves the guard out, because
//! those tests bind a source on loopback and ask a tool for it; this file is compiled against the
//! tools as a dependency, so here the guard is on.

use refinery_tools::http;
use url::Url;

#[tokio::test]
async fn a_url_written_as_an_address_on_this_machine_is_refused_before_it_is_sent() {
	let url = Url::parse("http://127.0.0.1:8080/admin").unwrap();
	let said = http::public_get(&url, "text/plain", &[])
		.await
		.expect_err("a refusal")
		.to_string();
	assert!(said.contains("refused"), "{said}");
	assert!(said.contains("127.0.0.1"), "{said}");
}

#[tokio::test]
async fn a_name_that_resolves_to_this_machine_is_refused() {
	let url = Url::parse("http://localhost:8080/admin").unwrap();
	let said = http::public_get(&url, "text/plain", &[])
		.await
		.expect_err("a refusal")
		.to_string();
	assert!(said.contains("refused"), "{said}");
	assert!(said.contains("localhost"), "{said}");
}
