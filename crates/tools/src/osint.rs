//! `dns_lookup`, `tls_cert` and `http_headers`: what a name publishes about itself.
//!
//! The two tools that connect, `tls_cert` and `http_headers`, only reach the public internet:
//! a name that resolves to a loopback, private, link-local or reserved address is refused.
//!
//! Submodules: dns, tls and headers, one tool each.

mod dns;
mod headers;
mod tls;

pub use dns::DnsLookup;
pub use headers::HttpHeaders;
pub use tls::TlsCert;

use rig::tool::ToolExecutionError;

/// Where a tool that connects may go is the client's rule, and the two that connect here keep it.
pub(crate) use crate::http::is_public;

pub(super) fn cut(text: &str, max_chars: usize) -> String {
	if text.chars().count() <= max_chars {
		text.to_string()
	} else {
		let mut cut: String = text.chars().take(max_chars).collect();
		cut.push('…');
		cut
	}
}

/// A domain as a fully qualified name, with the final dot.
pub(super) fn validate_domain(raw: &str) -> Result<String, ToolExecutionError> {
	let name = raw.trim().trim_end_matches('.');
	if name.is_empty()
		|| name.len() > 253
		|| !name
			.chars()
			.all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
		|| name
			.split('.')
			.any(|label| label.is_empty() || label.len() > 63)
	{
		return Err(ToolExecutionError::other(format!(
			"'{raw}' is not a domain name"
		)));
	}
	Ok(format!("{name}."))
}

pub use super::dates::civil_from_days;

/// How many single-character insertions, deletions or changes turn `a` into `b`.
pub(super) fn edits(a: &str, b: &str) -> usize {
	let b: Vec<char> = b.chars().collect();
	let mut row: Vec<usize> = (0..=b.len()).collect();
	for (at, left) in a.chars().enumerate() {
		let mut next = vec![at + 1];
		for (at, right) in b.iter().enumerate() {
			next.push(
				(if left == *right { 0 } else { 1 } + row[at])
					.min(row[at + 1] + 1)
					.min(next[at] + 1),
			);
		}
		row = next;
	}
	row[b.len()]
}

#[cfg(test)]
mod tests;
