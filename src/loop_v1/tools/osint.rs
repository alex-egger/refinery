//! `dns_lookup`, `tls_cert` and `http_headers`: what a name publishes about itself.
//!
//! The two tools that connect, `tls_cert` and `http_headers`, only reach the public internet:
//! a name that resolves to a loopback, private, link-local or reserved address is refused.
//!
//! Submodules: [`dns`], [`tls`] and [`headers`], one tool each.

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

/// Days since 1970-01-01 as a civil date (Howard Hinnant's algorithm). The memory file's
/// timestamps are made from it too.
pub(crate) fn civil_from_days(days: i64) -> (i64, u32, u32) {
	let z = days + 719_468;
	let era = z.div_euclid(146_097);
	let doe = z.rem_euclid(146_097);
	let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
	let year = yoe + era * 400;
	let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
	let mp = (5 * doy + 2) / 153;
	let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
	let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
	(if month <= 2 { year + 1 } else { year }, month, day)
}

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
mod tests {
	use super::dns::{DnsLookupArgs, dns_lookup_exec};
	use super::headers::{HttpHeadersArgs, http_headers_exec};
	use super::tls::{TlsCertArgs, tls_cert_exec};
	use super::*;

	#[test]
	fn private_and_reserved_addresses_are_not_public() {
		for refused in [
			"127.0.0.1",
			"10.1.2.3",
			"172.16.5.6",
			"192.168.1.1",
			"169.254.169.254",
			"0.0.0.0",
			"0.1.2.3",
			"100.64.0.1",
			"198.18.0.1",
			"255.255.255.255",
			"::1",
			"fe80::1",
			"fc00::1",
			"fd12::1",
			"fec0::1",
			"::ffff:127.0.0.1",
		] {
			let ip: IpAddr = refused.parse().unwrap();
			assert!(!is_public(ip), "{refused}");
		}
		for public in [
			"8.8.8.8",
			"1.1.1.1",
			"93.184.215.14",
			"2606:2800::1",
			"100.63.255.255",
			"100.128.0.1",
			"::ffff:8.8.8.8",
		] {
			let ip: IpAddr = public.parse().unwrap();
			assert!(is_public(ip), "{public}");
		}
	}

	#[test]
	fn two_names_are_compared_by_their_edits() {
		assert_eq!(edits("paypal.com", "paypal.com"), 0);
		assert_eq!(edits("paypa1.com", "paypal.com"), 1);
		assert_eq!(edits("paypal.net", "gmail.com"), 8);
		assert_eq!(edits("", "abc"), 3);
	}

	#[tokio::test]
	#[ignore = "makes real network requests"]
	async fn live_lookups_against_example_com() {
		let dns = dns_lookup_exec(DnsLookupArgs {
			name: "example.com".to_string(),
			record_type: Some("MX".to_string()),
			resolver: Some("1.1.1.1".to_string()),
		})
		.await
		.expect("dns");
		println!("{dns}");
		assert!(dns.contains("MX    "), "{dns}");

		let cert = tls_cert_exec(TlsCertArgs {
			host: "example.com".to_string(),
			port: None,
		})
		.await
		.expect("tls");
		println!("{cert}");
		assert!(cert.contains("subject: CN=example.com"), "{cert}");

		let headers = http_headers_exec(HttpHeadersArgs {
			url: "http://example.com".to_string(),
			method: None,
			max_hops: None,
			max_chars: None,
		})
		.await
		.expect("http");
		println!("{headers}");
		assert!(
			headers.contains("HTTP/1.1 200 OK") || headers.contains("HTTP/2.0 200"),
			"{headers}"
		);
		assert!(
			!headers.contains("set-cookie: sid"),
			"cookies stay redacted"
		);

		let refused = http_headers_exec(HttpHeadersArgs {
			url: "http://127.0.0.1:9/".to_string(),
			method: None,
			max_hops: None,
			max_chars: None,
		})
		.await
		.expect_err("loopback is refused");
		assert!(refused.to_string().contains("refused"), "{refused}");
	}
}
