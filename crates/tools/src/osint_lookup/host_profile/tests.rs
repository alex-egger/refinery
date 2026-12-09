use super::super::tests::{says, sibling, sources};
use super::*;

#[tokio::test]
async fn an_address_is_read_from_the_registry_and_from_what_the_scanners_heard() {
	let (endpoints, _) = sources();
	let found = host_profile_in(
		&HostProfileArgs {
			ip: "8.8.8.8".to_string(),
		},
		&endpoints,
	)
	.await
	.unwrap();
	assert!(
			found.contains(
				"network: 8.8.8.0/24 · announced: yes · block 8.0.0.0/8, Administered by ARIN\norigin: AS15169 GOOGLE - Google LLC\nports: 53, 443\nhost names: dns.google, weihnachtsgruss.axpo.com\nvulnerabilities: none named\ncpe: cpe:/a:google:dns\ntags: pqc\nurls: http://127.0.0.1:"
			) && found.contains("/internetdb/8.8.8.8 · http://127.0.0.1:"),
			"{found}"
		);

	// An address the scanners have not heard of, in a block that is not announced.
	let mut quiet = endpoints.clone();
	quiet.ripestat = sibling(&endpoints.ripestat, "/ripe-quiet");
	let found = host_profile_in(
		&HostProfileArgs {
			ip: "203.0.113.7".to_string(),
		},
		&quiet,
	)
	.await
	.unwrap();
	assert!(
			found.contains(
				"network: 203.0.113.7 · announced: no · block 203.0.113.0/24, Documentation (TEST-NET-3)\norigin: none, the address is not announced\nports: none on record, and no vulnerabilities named: the scans have not heard this address\n"
			),
			"{found}"
		);

	// One source down: the other still answers, and the answer says which did not.
	let mut down = endpoints.clone();
	down.ripestat = sibling(&endpoints.ripestat, "/ripe-down");
	let found = host_profile_in(
		&HostProfileArgs {
			ip: "8.8.8.8".to_string(),
		},
		&down,
	)
	.await
	.unwrap();
	assert!(
		found.contains("network: RIPEstat did not answer: 127.0.0.1 answered 503: later\n")
			&& found.contains("ports: 53, 443\n"),
		"{found}"
	);
	// A scan with nothing on record is still an answer: the call speaks, and says which source did not.
	let found = host_profile_in(
		&HostProfileArgs {
			ip: "8.8.4.4".to_string(),
		},
		&down,
	)
	.await
	.unwrap();
	assert!(
		found.contains("network: RIPEstat did not answer: 127.0.0.1 answered 503: later\n")
			&& found.contains("ports: none on record"),
		"{found}"
	);
	// Neither answering is the one failure.
	let mut deaf = down;
	deaf.internetdb = sibling(&endpoints.internetdb, "/internetdb-down");
	let said = says(
		host_profile_in(
			&HostProfileArgs {
				ip: "8.8.4.4".to_string(),
			},
			&deaf,
		)
		.await,
	)
	.await;
	assert!(
		said.contains(
			"neither source answered: 127.0.0.1 answered 503: later; 127.0.0.1 answered 503: later"
		),
		"{said}"
	);
	let said = says(
		host_profile_in(
			&HostProfileArgs {
				ip: "8.8.8.8.256".to_string(),
			},
			&endpoints,
		)
		.await,
	)
	.await;
	assert!(
		said.contains("ip must be an IPv4 or IPv6 address"),
		"{said}"
	);
}
