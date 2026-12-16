use std::net::IpAddr;

use super::dns::{DnsLookupArgs, dns_lookup_exec};
use super::headers::{HttpHeadersArgs, http_headers_exec};
use super::tls::{TlsCertArgs, tls_cert_exec};
use super::*;

/// Every range the guard names, one address from each, and where a range has an edge, the
/// address on its public side: an entry nobody names is an entry a wrong mask would keep.
#[test]
fn private_and_reserved_addresses_are_not_public() {
	for refused in [
		"127.0.0.1", // loopback
		"10.1.2.3",  // private
		"172.16.5.6",
		"172.31.255.255",
		"192.168.1.1",
		"169.254.169.254", // link-local
		"0.0.0.0",         // unspecified
		"0.1.2.3",         // this network
		"224.0.0.1",       // multicast
		"239.255.255.255",
		"255.255.255.255", // broadcast
		"192.0.2.1",       // documentation
		"198.51.100.7",
		"203.0.113.9",
		"100.64.0.1", // shared address space
		"100.127.255.255",
		"198.18.0.1", // benchmarking
		"198.19.255.255",
		"::1",     // loopback
		"::",      // unspecified
		"fe80::1", // link-local
		"fc00::1", // unique local
		"fd12::1",
		"fec0::1",     // site-local, deprecated
		"ff02::1",     // multicast
		"2001:db8::1", // documentation
		"2001:db8:ffff::1",
		"3fff::1", // documentation
		"3fff:0fff:ffff::1",
		"::ffff:127.0.0.1", // an IPv4 address in IPv6's dress is that address
		"::ffff:10.1.2.3",
		"::ffff:224.0.0.1",
		"::ffff:192.0.2.1",
	] {
		let ip: IpAddr = refused.parse().unwrap();
		assert!(!is_public(ip), "{refused}");
	}
	for public in [
		"8.8.8.8",
		"1.1.1.1",
		"93.184.215.14",
		"100.63.255.255", // below the shared range
		"100.128.0.1",    // above it
		"8.64.0.1",       // its second octet alone makes nothing shared
		"9.127.255.255",
		"198.20.0.1", // above the benchmarking range
		"172.15.255.255",
		"172.32.0.1",
		"192.169.0.1",
		"223.255.255.255",
		"2606:2800::1",
		"2001:4860::8888",
		"3fff:1000::1", // documentation ends at 3fff:0fff
		"3fff:f000::1",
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
