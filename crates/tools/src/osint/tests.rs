use std::net::IpAddr;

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
