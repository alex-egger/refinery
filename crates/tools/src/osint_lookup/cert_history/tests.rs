use super::super::tests::{sibling, sources};
use super::*;

#[tokio::test]
async fn issuances_are_shown_newest_first_with_the_names_and_issuers_counted() {
	let (endpoints, seen) = sources();
	let found = cert_history_in(
		&CertHistoryArgs {
			domain: "EXAMPLE.com".to_string(),
			limit: None,
		},
		&endpoints,
	)
	.await
	.unwrap();
	assert!(
		found.starts_with("cert_history: example.com · Cert Spotter · asked 20")
			&& found.contains(" · 3 issuance(s), newest first, 3 shown\n"),
		"{found}"
	);
	assert!(
		found.contains("names: *.example.com, example.com, dev.example.com\n"),
		"{found}"
	);
	assert!(
			found.contains(
				"issuers: Example Issuing CA 1 (1), Let's Encrypt (1), SSL.com (1)\nfirst not_before 2026-09-17 · latest not_before 2026-11-24 · revoked: 1\n"
			),
			"{found}"
		);
	assert!(
			found.contains(
				"1. 2026-11-24 → 2027-02-22  ok  *.example.com, example.com, dev.example.com  Example Issuing CA 1  sha256 4ec2d2ad14563fec…\n2. 2026-10-20 → 2027-01-18  revoked  example.com  Let's Encrypt  sha256 56a7acf53c6fb22f…\n"
			),
			"{found}"
		);
	assert!(
		found.contains("\nurl: http://127.0.0.1:")
			&& found.contains(
				"/issuances?domain=example.com&include_subdomains=true&expand=dns_names&expand=issuer\n"
			),
		"{found}"
	);
	// Fewer than there are: the rest is counted.
	let found = cert_history_in(
		&CertHistoryArgs {
			domain: "example.com".to_string(),
			limit: Some(1),
		},
		&endpoints,
	)
	.await
	.unwrap();
	assert!(
		found.contains("[... 2 earlier issuance(s) not shown; ask with a larger limit]\n"),
		"{found}"
	);
	// None at all is an answer, not an error.
	let mut empty = endpoints.clone();
	empty.certspotter = sibling(&endpoints.certspotter, "/issuances-empty");
	let found = cert_history_in(
		&CertHistoryArgs {
			domain: "example.com".to_string(),
			limit: None,
		},
		&empty,
	)
	.await
	.unwrap();
	assert!(
		found.contains(
			"0 issuance(s), newest first, 0 shown\nno issuance is logged for this name"
		),
		"{found}"
	);
	assert_eq!(seen.lock().unwrap().len(), 3);
}
