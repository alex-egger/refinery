use super::cert_history::{CertHistoryArgs, cert_history_in};
use super::host_profile::{HostProfileArgs, host_profile_in};
use super::rdap::{RdapLookupArgs, rdap_lookup_in};
use super::*;
use crate::http::standin::{self, Route, Seen};

const DOMAIN: &str = r#"{"objectClassName":"domain","handle":"2336799_DOMAIN_COM-VRSN","ldhName":"EXAMPLE.COM","status":["client delete prohibited","client transfer prohibited"],"entities":[{"objectClassName":"entity","handle":"376","roles":["registrar"],"publicIds":[{"type":"IANA Registrar ID","identifier":"376"}],"vcardArray":["vcard",[["version",{},"text","4.0"],["fn",{},"text","RESERVED-Internet Assigned Numbers Authority"]]],"entities":[{"objectClassName":"entity","roles":["abuse"],"vcardArray":["vcard",[["fn",{},"text",""],["email",{},"text",""]]]}]}],"events":[{"eventAction":"registration","eventDate":"1995-08-14T04:00:00Z"},{"eventAction":"expiration","eventDate":"2027-08-13T04:00:00Z"},{"eventAction":"last changed","eventDate":"2026-08-14T08:01:43Z"},{"eventAction":"last update of RDAP database","eventDate":"2026-12-05T18:54:58Z"}],"secureDNS":{"delegationSigned":true},"nameservers":[{"objectClassName":"nameserver","ldhName":"ELLIOTT.NS.CLOUDFLARE.COM"},{"objectClassName":"nameserver","ldhName":"HERA.NS.CLOUDFLARE.COM"}]}"#;

const NETWORK: &str = r#"{"objectClassName":"ip network","handle":"NET-8-8-8-0-2","startAddress":"8.8.8.0","endAddress":"8.8.8.255","ipVersion":"v4","name":"GOGL","type":"DIRECT ALLOCATION","parentHandle":"NET-8-0-0-0-1","status":["active"],"cidr0_cidrs":[{"v4prefix":"8.8.8.0","length":24}],"entities":[{"handle":"GOGL","roles":["registrant"],"vcardArray":["vcard",[["version",{},"text","4.0"],["fn",{},"text","Google LLC"]]],"entities":[{"handle":"ABUSE5250-ARIN","roles":["abuse"],"vcardArray":["vcard",[["version",{},"text","4.0"],["fn",{},"text","Google LLC"],["email",{},"text","abuse@google.com"],["adr",{"label":"1600 Amphitheatre\nParkway\nMountain View\nCA\n94043\nUS"},"text",["","","1600 Amphitheatre Parkway","Mountain View","CA","94043","US"]]]]}]}],"remarks":[{"title":"Registration Comments","description":["Please note that the recommended way to file abuse complaints are located in the following links.","","To report abuse: https://www.google.com/contact/"]}],"links":[{"rel":"self","href":"https://rdap.arin.net/registry/ip/8.8.8.8"}]}"#;

const AUTNUM: &str = r#"{"objectClassName":"autnum","handle":"AS15169","startAutnum":15169,"endAutnum":15169,"name":"GOOGLE","type":"Direct Allocation","country":"US","status":["active"],"entities":[{"handle":"GOGL","roles":["registrant"],"vcardArray":["vcard",[["version",{},"text","4.0"],["fn",{},"text","Google LLC"]]]}]}"#;

const CERTS: &str = r#"[
{"id":"17232708246","tbs_sha256":"93758dd5","cert_sha256":"4ee441f6946d02e1971d1a40177a1982105f4299046c4338a9bb16f5fa1ce192","dns_names":["*.example.com","example.com"],"pubkey_sha256":"48613e13","not_before":"2026-09-17T00:00:00Z","not_after":"2026-12-13T21:47:42Z","revoked":false,"issuer":{"friendly_name":"SSL.com","name":"C=US, O=SSL Corporation, CN=Cloudflare TLS Issuing RSA CA 3"}},
{"id":"17383412688","tbs_sha256":"b93c1387","cert_sha256":"56a7acf53c6fb22f50afb016b1b0fb59a9fe2b3524b1aa869f36d8e7ddb0eaad","dns_names":["example.com"],"pubkey_sha256":"3caa3576","not_before":"2026-10-20T00:00:00Z","not_after":"2027-01-18T23:59:59Z","revoked":true,"issuer":{"friendly_name":"Let's Encrypt"}},
{"id":"17433287100","tbs_sha256":"045a5fd4","cert_sha256":"4ec2d2ad14563fec16af62c6e1959fe7351b6559962d82c87de8eff5dee8d665","dns_names":["*.example.com","example.com","dev.example.com"],"pubkey_sha256":"3116c9c5","not_before":"2026-11-24T12:00:00Z","not_after":"2027-02-22T12:00:00Z","issuer":{"name":"C=US, O=Example CA, CN=Example Issuing CA 1"}}
]"#;

const SCAN: &str = r#"{"cpes":["cpe:/a:google:dns"],"hostnames":["dns.google","weihnachtsgruss.axpo.com"],"ip":"8.8.8.8","ports":[53,443],"tags":["pqc"],"vulns":[]}"#;

const RIPE: &str = r#"{"messages":[],"status":"ok","data":{"is_less_specific":false,"announced":true,"asns":[{"asn":15169,"holder":"GOOGLE - Google LLC"}],"resource":"8.8.8.0/24","type":"prefix","block":{"resource":"8.0.0.0/8","desc":"Administered by ARIN","name":"IANA IPv4 Address Space Registry"}}}"#;

const QUIET: &str = r#"{"messages":[],"status":"ok","data":{"announced":false,"asns":[],"resource":"203.0.113.7","type":"prefix","block":{"resource":"203.0.113.0/24","desc":"Documentation (TEST-NET-3) (according to [RFC 5737]; date of allocation: January 2010)","name":"IANA IPv4 Special Purpose Address Registry"}}}"#;

/// The same stand-in as `url`, at another path.
pub(super) fn sibling(url: &str, path: &str) -> String {
	format!(
		"{}{path}",
		Url::parse(url).unwrap().origin().ascii_serialization()
	)
}

pub(super) fn sources() -> (Endpoints, Seen) {
	let (base, seen) = standin::serve(vec![
		Route {
			location: Some("/verisign/domain/example.com".to_string()),
			..standin::route("/domain/example.com", 302, "application/rdap+json", "")
		},
		standin::route(
			"/verisign/domain/example.com",
			200,
			"application/rdap+json",
			DOMAIN,
		),
		standin::route(
			"/domain/none.example",
			404,
			"application/rdap+json",
			r#"{"errorCode":404,"title":"Not Found","description":"No data found for <a>none.example</a>"}"#,
		),
		standin::route("/ip/8.8.8.8", 200, "application/rdap+json", NETWORK),
		standin::route("/ip/8.8.4.4", 503, "text/plain", "later"),
		standin::route("/autnum/15169", 200, "application/rdap+json", AUTNUM),
		standin::route("/issuances", 200, "application/json", CERTS),
		standin::route("/issuances-empty", 200, "application/json", "[]"),
		standin::route(
			"/issuances-busy",
			429,
			"application/json",
			r#"{"error":"rate limited"}"#,
		),
		standin::route("/internetdb/8.8.8.8", 200, "application/json", SCAN),
		standin::route("/internetdb-down/8.8.4.4", 503, "text/plain", "later"),
		standin::route(
			"/internetdb/203.0.113.7",
			404,
			"application/json",
			r#"{"detail":"No information available"}"#,
		),
		standin::route("/ripe", 200, "application/json", RIPE),
		standin::route("/ripe-quiet", 200, "application/json", QUIET),
		standin::route("/ripe-down", 503, "text/plain", "later"),
	]);
	let endpoints = Endpoints {
		rdap: base.clone(),
		certspotter: format!("{base}/issuances"),
		internetdb: format!("{base}/internetdb"),
		ripestat: format!("{base}/ripe"),
		..Endpoints::live()
	};
	(endpoints, seen)
}

pub(super) async fn says(result: Result<String, ToolExecutionError>) -> String {
	match result {
		Ok(found) => panic!("the call was followed: {found}"),
		Err(error) => error.to_string(),
	}
}

/// Live smoke, run by hand, with no key:
/// `cargo test --locked -- --ignored live_`
#[tokio::test]
#[ignore = "makes real network requests"]
async fn live_lookups_without_a_key() {
	let endpoints = Endpoints::live();
	let said = |found: Result<String, ToolExecutionError>| {
		found.unwrap_or_else(|error| format!("(not answered) {error}"))
	};
	for name in ["example.com", "8.8.8.8", "AS15169"] {
		let args = RdapLookupArgs {
			name: name.to_string(),
		};
		eprintln!(
			"--- rdap {name}\n{}",
			said(rdap_lookup_in(&args, &endpoints).await)
		);
	}
	eprintln!(
		"--- certificates\n{}",
		said(
			cert_history_in(
				&CertHistoryArgs {
					domain: "example.com".to_string(),
					limit: Some(5),
				},
				&endpoints,
			)
			.await
		)
	);
	eprintln!(
		"--- host\n{}",
		said(
			host_profile_in(
				&HostProfileArgs {
					ip: "8.8.8.8".to_string(),
				},
				&endpoints,
			)
			.await
		)
	);
}
