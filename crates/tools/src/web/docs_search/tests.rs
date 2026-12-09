use super::*;

#[test]
fn parses_duckduckgo_results_and_unwraps_redirects() {
	let html = r#"<div class="result"><a class="result__a" href="//duckduckgo.com/l/?uddg=https%3A%2F%2Fdocs.rs%2Fwreq">wreq docs</a><div class="result__snippet">HTTP client</div></div><div class="result"><a class="result__a" href="javascript:alert(1)">bad</a></div>"#;
	let results = parse_search_results(html, 5);
	assert_eq!(results.len(), 1);
	assert_eq!(results[0].title, "wreq docs");
	assert_eq!(results[0].url, "https://docs.rs/wreq");
	assert_eq!(results[0].snippet, "HTTP client");
}
