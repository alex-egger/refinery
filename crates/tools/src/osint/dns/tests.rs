use super::super::tls::tls_host;
use super::*;
use hickory_resolver::proto::rr::{
	Name,
	rdata::{A, AAAA, CNAME, NS, PTR},
};
use std::net::{Ipv4Addr, Ipv6Addr};

#[test]
fn names_are_validated_and_reversed() {
	assert_eq!(validate_domain(" example.com. ").unwrap(), "example.com.");
	assert_eq!(
		validate_domain("_sip._tcp.example.com").unwrap(),
		"_sip._tcp.example.com."
	);
	for bad in [
		"",
		"a..b",
		"exa mple.com",
		"example.com/path",
		"https://example.com",
	] {
		assert!(validate_domain(bad).is_err(), "{bad}");
	}
	assert_eq!(
		reverse_name("8.8.8.8".parse().unwrap()),
		"8.8.8.8.in-addr.arpa."
	);
	assert_eq!(
		reverse_name("2001:db8::1".parse().unwrap()),
		"1.0.".to_string() + &"0.".repeat(22) + "8.b.d.0.1.0.0.2.ip6.arpa.",
	);
	assert_eq!(tls_host("https://example.com/").unwrap().0, "example.com");
	assert!(tls_host("example.com:8443").is_err());
	assert!(tls_host("exa mple.com").is_err());
	assert_eq!(
		tls_host("127.0.0.1").unwrap().1,
		Some("127.0.0.1".parse().unwrap())
	);
	assert!(matches!(lookup_kind(None), Ok(Lookup::Summary)));
	assert!(matches!(
		lookup_kind(Some(" mx ")),
		Ok(Lookup::Single(RecordType::MX))
	));
	assert!(lookup_kind(Some("AXFR")).is_err());
}

#[test]
fn records_are_shaped_for_reading() {
	let name = |s: &str| s.parse::<Name>().unwrap();
	assert_eq!(
		format_rdata(&RData::A(A(Ipv4Addr::new(1, 2, 3, 4)))).unwrap(),
		"1.2.3.4"
	);
	assert_eq!(
		format_rdata(&RData::AAAA(AAAA(Ipv6Addr::new(
			0x2606, 0x2800, 0, 0, 0, 0, 0, 1
		))))
		.unwrap(),
		"2606:2800::1"
	);
	assert_eq!(
		format_rdata(&RData::NS(NS(name("a.iana-servers.net.")))).unwrap(),
		"a.iana-servers.net."
	);
	assert_eq!(
		format_rdata(&RData::CNAME(CNAME(name("www.example.com.")))).unwrap(),
		"www.example.com."
	);
	assert_eq!(
		format_rdata(&RData::PTR(PTR(name("dns.google.")))).unwrap(),
		"dns.google."
	);
}
