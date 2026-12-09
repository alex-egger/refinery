use super::super::cert_history::{CertHistoryArgs, cert_history_in};
use super::super::tests::{says, sibling, sources};
use super::*;

#[test]
fn a_name_is_a_domain_an_address_or_a_number() {
	assert!(matches!(ask_of(" example.com "), Ok(Ask::Domain(name)) if name == "example.com"));
	assert!(matches!(ask_of("AS15169"), Ok(Ask::Autnum(15169))));
	assert!(matches!(ask_of("15169"), Ok(Ask::Autnum(15169))));
	assert!(matches!(ask_of("2001:db8::1"), Ok(Ask::Ip(ip)) if ip.is_ipv6()));
	for bad in ["", "a b.com", "https://example.com", "AS", "localhost"] {
		assert!(ask_of(bad).is_err(), "{bad}");
	}
}

#[tokio::test]
async fn a_domain_is_read_through_the_registry_it_was_sent_to() {
	let (endpoints, seen) = sources();
	let args = RdapLookupArgs {
		name: "example.com".to_string(),
	};
	let found = rdap_lookup_in(&args, &endpoints).await.unwrap();
	assert!(
		found.starts_with("rdap_lookup: domain example.com · asked 127.0.0.1 · "),
		"{found}"
	);
	assert!(
			found.contains(
				"name: example.com\nhandle: 2336799_DOMAIN_COM-VRSN\nstatus: client delete prohibited, client transfer prohibited\n"
			),
			"{found}"
		);
	assert!(
			found.contains(
				"dates: registered 1995-08-14, expires 2027-08-13, changed 2026-08-14, registry updated 2026-12-05\n"
			),
			"{found}"
		);
	assert!(
		found.contains(
			"dnssec: signed\nname servers: elliott.ns.cloudflare.com, hera.ns.cloudflare.com\n"
		),
		"{found}"
	);
	// An entity with nothing in it is left out; a nested one is read.
	assert_eq!(found.matches("registrar:").count(), 1, "{found}");
	assert!(
		found.contains(
			"registrar: RESERVED-Internet Assigned Numbers Authority (376) · IANA ID 376\n"
		),
		"{found}"
	);
	assert!(
		found.contains("record: http://127.0.0.1:")
			&& found.ends_with("/verisign/domain/example.com\n"),
		"{found}"
	);
	// The redirect was followed to the registry.
	let asked = seen.lock().unwrap().clone();
	assert!(
		asked[0].starts_with("GET /domain/example.com HTTP/1.1 | "),
		"{asked:?}"
	);
	assert!(
		asked[1].starts_with("GET /verisign/domain/example.com HTTP/1.1 | "),
		"{asked:?}"
	);
}

#[tokio::test]
async fn a_network_and_a_number_show_who_holds_them() {
	let (endpoints, _) = sources();
	let found = rdap_lookup_in(
		&RdapLookupArgs {
			name: "8.8.8.8".to_string(),
		},
		&endpoints,
	)
	.await
	.unwrap();
	assert!(
			found.contains("network: 8.8.8.0 - 8.8.8.255 · 8.8.8.0/24\nhandle: NET-8-8-8-0-2\nname: GOGL · type: DIRECT ALLOCATION\nparent: NET-8-0-0-0-1\nstatus: active\n"),
			"{found}"
		);
	assert!(
			found.contains("registrant: Google LLC (GOGL)\nabuse: Google LLC (ABUSE5250-ARIN) <abuse@google.com> · 1600 Amphitheatre Parkway, Mountain View, CA, 94043, US\n"),
			"{found}"
		);
	assert!(
		found.contains("remark Registration Comments: Please note that the recommended way"),
		"{found}"
	);

	let found = rdap_lookup_in(
		&RdapLookupArgs {
			name: "AS15169".to_string(),
		},
		&endpoints,
	)
	.await
	.unwrap();
	assert!(
			found.contains(
				"rdap_lookup: autnum AS15169 · asked 127.0.0.1 · "
			) && found.contains("autnum: 15169\nhandle: AS15169\nname: GOOGLE · type: Direct Allocation · country: US\nstatus: active\nregistrant: Google LLC (GOGL)\n"),
			"{found}"
		);
}

#[tokio::test]
async fn a_registry_without_a_record_says_so_and_a_refusal_is_an_error() {
	let (endpoints, seen) = sources();
	let found = rdap_lookup_in(
		&RdapLookupArgs {
			name: "none.example".to_string(),
		},
		&endpoints,
	)
	.await
	.unwrap();
	assert!(
		found.contains("no record: Not Found: No data found for none.example\n"),
		"{found}"
	);
	// A path that is not routed answers a 404 with plain words: still an absence.
	let found = rdap_lookup_in(
		&RdapLookupArgs {
			name: "example.org".to_string(),
		},
		&endpoints,
	)
	.await
	.unwrap();
	assert!(found.contains("no record: nothing here\n"), "{found}");
	// Anything else is a refusal, with its status.
	let said = says(
		rdap_lookup_in(
			&RdapLookupArgs {
				name: "8.8.4.4".to_string(),
			},
			&endpoints,
		)
		.await,
	)
	.await;
	assert!(said.contains("127.0.0.1 answered 503: later"), "{said}");

	let mut busy = endpoints.clone();
	busy.certspotter = sibling(&endpoints.certspotter, "/issuances-busy");
	let said = says(
		cert_history_in(
			&CertHistoryArgs {
				domain: "example.com".to_string(),
				limit: None,
			},
			&busy,
		)
		.await,
	)
	.await;
	assert!(
		said.contains("127.0.0.1 answered 429 (the source is limiting"),
		"{said}"
	);
	assert_eq!(seen.lock().unwrap().len(), 4);
}
