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

use std::net::IpAddr;

use rig::tool::ToolExecutionError;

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

/// Whether an address can only be somewhere on the public internet.
pub(super) fn is_public(ip: IpAddr) -> bool {
	match ip.to_canonical() {
		IpAddr::V4(v4) => {
			let [a, b, _, _] = v4.octets();
			let shared = a == 100 && (64..=127).contains(&b);
			let benchmark = a == 198 && (18..=19).contains(&b);
			!(v4.is_loopback()
				|| v4.is_private()
				|| v4.is_link_local()
				|| v4.is_unspecified()
				|| v4.is_multicast()
				|| v4.is_broadcast()
				|| v4.is_documentation()
				|| a == 0
				|| shared
				|| benchmark)
		}
		IpAddr::V6(v6) => {
			// Site-local (fec0::/10) is deprecated, but still routed on some networks.
			let octets = v6.octets();
			let site_local = (octets[0] == 0xfe) && (octets[1] & 0xc0) == 0xc0;
			// 2001:db8::/32 and 3fff::/20 are for documentation.
			let documented = (octets[..4] == [0x20, 0x01, 0x0d, 0xb8])
				|| (octets[..2] == [0x3f, 0xff] && (octets[2] & 0xf0) == 0xf0);
			!(v6.is_loopback()
				|| v6.is_unspecified()
				|| v6.is_multicast()
				|| v6.is_unique_local()
				|| v6.is_unicast_link_local()
				|| documented
				|| site_local)
		}
	}
}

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
