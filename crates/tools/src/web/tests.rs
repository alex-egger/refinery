use super::*;

#[test]
fn validates_urls_and_credentials() {
	assert!(parse_http_url("https://docs.rs/wreq").is_ok());
	assert!(parse_http_url("file:///etc/passwd").is_err());
	assert!(parse_http_url("https://user:pass@example.com").is_err());
}

#[test]
fn extracts_documentation_text_and_bounds_output() {
	let html = html2text::from_read(
		"<html><body><h1>API</h1><p>Hello <b>docs</b>.</p></body></html>".as_bytes(),
		80,
	)
	.expect("render test HTML");
	let text = normalize_text(&html);
	assert!(text.contains("API"));
	assert!(text.contains("Hello"));
	assert!(text.contains("docs"));
	let (short, truncated) = truncate("abcdef".to_string(), 3);
	assert!(truncated);
	assert!(short.starts_with("abc"));
}
