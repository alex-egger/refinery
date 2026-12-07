//! Bounded native documentation search and HTTP text fetching, kept as sources.
//!
//! One concern a file, under this one: `fetch`, the page `web_fetch` reads and keeps, and
//! `docs_search`, the documentation search; the URL and text helpers the tools share are here.

use rig::tool::ToolExecutionError;
use url::Url;

mod docs_search;
mod fetch;

pub use docs_search::DocsSearch;
pub(super) use docs_search::parse_search_results;
pub use fetch::WebFetch;
pub(super) use fetch::{
	FRESH_FOR, Fetched, Read, decode, fetch, hex, keep, read, source, whole,
};

/// An http/https URL a web tool will open: with a host and without credentials.
pub(super) fn parse_http_url(raw: &str) -> Result<Url, ToolExecutionError> {
	let url = Url::parse(raw.trim())
		.map_err(|e| ToolExecutionError::other(format!("invalid URL: {e}")))?;
	validate_http_url(&url)?;
	Ok(url)
}

pub(super) fn validate_http_url(url: &Url) -> Result<(), ToolExecutionError> {
	if !matches!(url.scheme(), "http" | "https") {
		return Err(ToolExecutionError::other(
			"only http/https URLs are allowed",
		));
	}
	if url.host_str().is_none() {
		return Err(ToolExecutionError::other("URL must include a host"));
	}
	if !url.username().is_empty() || url.password().is_some() {
		return Err(ToolExecutionError::other(
			"credential-bearing URLs are not allowed",
		));
	}
	Ok(())
}

pub(super) fn collapse(input: &str) -> String {
	input.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(super) fn normalize_text(input: &str) -> String {
	let mut output = String::new();
	let mut blank = false;
	for line in input.lines() {
		let line = line
			.trim_end()
			.chars()
			.filter(|c| !c.is_control() || *c == '\t')
			.collect::<String>();
		if line.trim().is_empty() {
			if blank {
				continue;
			}
			blank = true;
		} else {
			blank = false;
		}
		output.push_str(&line);
		output.push('\n');
	}
	output.trim().to_string()
}

pub(super) fn truncate(text: String, max: usize) -> (String, bool) {
	if text.chars().count() <= max {
		return (text, false);
	}
	let mut output: String = text.chars().take(max).collect();
	output.push_str("\n\n[...truncated; increase max_chars or fetch a narrower document]");
	(output, true)
}
#[cfg(test)]
mod tests {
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
}
