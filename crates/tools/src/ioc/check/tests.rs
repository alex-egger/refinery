use std::time::Instant;

use super::super::nvd::NVD_PAUSE;
use super::*;
use crate::http::standin::{self, Seen};
use url::Url;

const KEV: &str = r#"{"title":"CISA Catalog of Known Exploited Vulnerabilities","catalogVersion":"2026.12.04","count":2,"vulnerabilities":[
{"cveID":"CVE-2024-3094","vendorProject":"XZ","product":"XZ Utils","vulnerabilityName":"XZ Utils Malicious Code Vulnerability","dateAdded":"2024-04-04T00:00:00.0000Z","shortDescription":"Malicious code.","requiredAction":"Apply updates.","dueDate":"2024-04-25T00:00:00.0000Z","knownRansomwareCampaignUse":"Known","notes":""},
{"cveID":"CVE-2025-2222","vendorProject":"Example","product":"Gateway","vulnerabilityName":"Example Gateway Injection Vulnerability","dateAdded":"2025-02-01T00:00:00.0000Z","dueDate":"2025-02-22T00:00:00.0000Z","knownRansomwareCampaignUse":"Unknown"}
]}"#;

const NVD: &str = r#"{"resultsPerPage":1,"startIndex":0,"totalResults":1,"format":"NVD_CVE","version":"2.0","timestamp":"2026-12-05T19:01:52.626","vulnerabilities":[{"cve":{"id":"CVE-2024-3094","sourceIdentifier":"secalert@redhat.com","published":"2024-03-29T17:15:21.150","lastModified":"2026-11-23T14:17:21.190","vulnStatus":"Modified","descriptions":[{"lang":"en","value":"Malicious code was discovered in the upstream tarballs of xz, starting with version 5.6.0. \r\nThrough a series of complex obfuscations, the liblzma build process extracts a prebuilt file."},{"lang":"es","value":"Se descubrió código malicioso."}],"metrics":{"cvssMetricV31":[{"source":"secalert@redhat.com","type":"Secondary","cvssData":{"version":"3.1","vectorString":"CVSS:3.1/AV:N/AC:L/PR:N/UI:N/S:C/C:H/I:H/A:H","baseScore":10.0,"baseSeverity":"CRITICAL"},"exploitabilityScore":3.9,"impactScore":5.9},{"source":"nvd@nist.gov","type":"Primary","cvssData":{"version":"3.1","vectorString":"CVSS:3.1/AV:N/AC:L/PR:N/UI:N/S:C/C:H/I:H/A:H","baseScore":10.0,"baseSeverity":"CRITICAL"}}]},"weaknesses":[{"description":[{"lang":"en","value":"CWE-506"}]}],"references":[{"url":"https://access.redhat.com/security/cve/CVE-2024-3094","source":"secalert@redhat.com"},{"url":"http://www.openwall.com/lists/oss-security/2024/03/29/10","source":"credential@vulnerability.org"}],"cveTags":[]}}]}"#;

const NVD_EMPTY: &str = r#"{"resultsPerPage":0,"startIndex":0,"totalResults":0,"format":"NVD_CVE","version":"2.0","timestamp":"2026-12-05T19:01:52.826","vulnerabilities":[]}"#;

const OSV: &str = r#"{"id":"CVE-2025-1111","summary":"Example Gateway: injected commands","details":"Long.","aliases":["GHSA-xxxx-yyyy-zzzz"],"published":"2025-01-20T10:00:00.000Z","modified":"2026-01-01T00:00:00Z","affected":[{"package":{"ecosystem":"Go","name":"github.com/example/gateway"},"ranges":[{"type":"SEMVER","events":[{"introduced":"0"},{"fixed":"1.4.2"}]},{"type":"GIT","repo":"https://github.com/example/gateway","events":[{"introduced":"0"},{"fixed":"a1b2c3"}]}]},{"package":null,"ranges":[{"type":"GIT","events":[{"introduced":"2d7d862"},{"last_affected":"fd1b975"}]}]}],"references":[{"type":"WEB","url":"https://example.test/advisory"}]}"#;

const ENGINES: &str = r#"{"data":{"id":"8.8.8.8","type":"ip_address","attributes":{"last_analysis_stats":{"harmless":90,"malicious":3,"suspicious":1,"undetected":0,"timeout":0,"failure":0},"last_analysis_date":1767225600,"reputation":0}}}"#;

const NO_ANALYSIS: &str =
	r#"{"data":{"id":"8.8.8.4","type":"ip_address","attributes":{"last_analysis_stats":{}}}}"#;

fn sources() -> (Endpoints, Seen) {
	let (base, seen) = standin::serve(vec![
		standin::route("/kev", 200, "application/json", KEV),
		standin::route("/nvd", 200, "application/json", NVD),
		standin::route("/nvd-empty", 200, "application/json", NVD_EMPTY),
		standin::route("/nvd-busy", 503, "text/plain", "later"),
		standin::route("/kev-busy", 503, "text/plain", "later"),
		standin::route("/osv-refused/CVE-1999-0001", 503, "text/plain", "later"),
		// What no route names is a 404: OSV without a record.
		standin::route("/osv/CVE-2025-1111", 200, "application/json", OSV),
		standin::route(
			"/internetdb/8.8.8.8",
			200,
			"application/json",
			r#"{"cpes":[],"hostnames":["dns.google"],"ip":"8.8.8.8","ports":[53,443],"tags":[],"vulns":["CVE-1999-0001"]}"#,
		),
		standin::route("/vt/ip_addresses/8.8.8.8", 200, "application/json", ENGINES),
		standin::route(
			"/vt/ip_addresses/8.8.8.4",
			200,
			"application/json",
			NO_ANALYSIS,
		),
		standin::route(
			"/vt-refused/ip_addresses/8.8.8.8",
			401,
			"application/json",
			r#"{"message":"Invalid key FAKEVTKEY0123456789"}"#,
		),
	]);
	let endpoints = Endpoints {
		kev: format!("{base}/kev"),
		nvd: format!("{base}/nvd"),
		osv: format!("{base}/osv"),
		internetdb: format!("{base}/internetdb"),
		virustotal: format!("{base}/vt"),
		..Endpoints::live()
	};
	(endpoints, seen)
}

fn keyed() -> Keys {
	serde_json::from_str(r#"{"virustotal":"FAKEVTKEY0123456789"}"#).unwrap()
}

fn sibling(url: &str, path: &str) -> String {
	format!(
		"{}{path}",
		Url::parse(url).unwrap().origin().ascii_serialization()
	)
}

async fn says(result: Result<String, ToolExecutionError>) -> String {
	match result {
		Ok(found) => panic!("the call was followed: {found}"),
		Err(error) => error.to_string(),
	}
}

#[tokio::test]
async fn a_cve_is_read_from_the_list_the_record_and_the_fixes() {
	let (endpoints, _) = sources();
	let found = ioc_check_in(
		&IocCheckArgs {
			ioc: "cve-2024-3094".to_string(),
		},
		&endpoints,
		&Keys::default(),
	)
	.await
	.unwrap_or_else(|error| panic!("{error}"));
	assert!(
			found.starts_with(
				"ioc_check: CVE-2024-3094 · CVE · asked 20"
			) && found.contains(" · what each source published, with its date; a list that does not name it is not a finding of safety\n"),
			"{found}"
		);
	assert!(
			found.contains(
				"known exploited: yes · on CISA's known-exploited list since 2024-04-04 · federal action due 2024-04-25 · ransomware use: Known · XZ XZ Utils: XZ Utils Malicious Code Vulnerability\n"
			),
			"{found}"
		);
	// The primary score of the list is read, not the first one.
	assert!(
			found.contains(
				"NVD: published 2024-03-29 · last modified 2026-11-23 · status Modified · CVSS 3.1 10.0 CRITICAL · CVSS:3.1/AV:N/AC:L/PR:N/UI:N/S:C/C:H/I:H/A:H · CWE-506\n"
			),
			"{found}"
		);
	assert!(
			found.contains("  Malicious code was discovered in the upstream tarballs of xz, starting with version 5.6.0.\n"),
			"{found}"
		);
	assert!(
		found.contains(
			"  2 reference(s) · first https://access.redhat.com/security/cve/CVE-2024-3094\n"
		),
		"{found}"
	);
	assert!(found.contains("OSV: no record of this ID\n"), "{found}");
	assert!(
		found.contains("urls: http://127.0.0.1:")
			&& found.contains("/nvd?cveId=CVE-2024-3094 · ")
			&& found.ends_with("/osv/CVE-2024-3094\n"),
		"{found}"
	);
}

#[tokio::test]
async fn a_cve_off_the_list_reads_its_fixes_and_an_empty_record_says_so() {
	let (endpoints, seen) = sources();
	let mut endpoints = endpoints;
	endpoints.nvd = sibling(&endpoints.nvd, "/nvd-empty");
	let found = ioc_check_in(
		&IocCheckArgs {
			ioc: "CVE-2025-1111".to_string(),
		},
		&endpoints,
		&Keys::default(),
	)
	.await
	.unwrap();
	assert!(
		found.contains(
			"known exploited: not on CISA's known-exploited list (catalog 2026.12.04, 2 entries)\n"
		),
		"{found}"
	);
	assert!(found.contains("NVD: no record of this ID\n"), "{found}");
	assert!(
			found.contains(
				"OSV: published 2025-01-20 · Example Gateway: injected commands · alias GHSA-xxxx-yyyy-zzzz · fixed in: github.com/example/gateway 1.4.2, github.com/example/gateway a1b2c3\n"
			),
			"{found}"
		);
	// The list is read once for this process: the second call did not ask for it again.
	assert_eq!(
		seen.lock()
			.unwrap()
			.iter()
			.filter(|line| line.starts_with("GET /kev "))
			.count(),
		1,
		"{:?}",
		seen.lock().unwrap()
	);
}

#[tokio::test]
async fn nvd_is_asked_no_faster_than_it_allows() {
	let (endpoints, seen) = sources();
	let started = Instant::now();
	for _ in 0..2 {
		record("CVE-2024-3094", &endpoints).await.unwrap();
	}
	assert!(started.elapsed() >= NVD_PAUSE, "{:?}", started.elapsed());
	assert_eq!(
		seen.lock()
			.unwrap()
			.iter()
			.filter(|line| line.starts_with("GET /nvd?cveId="))
			.count(),
		2
	);
}

#[tokio::test]
async fn an_address_is_read_by_the_scanners_and_by_the_engines_with_a_key() {
	let (endpoints, seen) = sources();
	let args = IocCheckArgs {
		ioc: "8.8.8.8".to_string(),
	};
	let found = ioc_check_in(&args, &endpoints, &Keys::default())
		.await
		.unwrap();
	assert!(
			found.contains(
				"Shodan InternetDB: ports 53, 443 · host names dns.google · vulnerabilities named: CVE-1999-0001 · tags none\nVirusTotal: not asked (no key: set `virustotal` in [keys] for engine results)\n"
			),
			"{found}"
		);
	let found = ioc_check_in(&args, &endpoints, &keyed()).await.unwrap();
	assert!(
			found.contains(
				"VirusTotal: 3 of 94 engines call it malicious, 1 suspicious · last analyzed 2026-01-01T00:00:00Z · reputation 0\n"
			),
			"{found}"
		);
	// The key went in its own header, and nowhere else.
	let asked = seen.lock().unwrap().clone();
	let vt = asked
		.iter()
		.find(|line| line.contains("/vt/ip_addresses/8.8.8.8"))
		.unwrap();
	assert!(vt.contains("x-apikey: FAKEVTKEY0123456789; "), "{vt}");
	// The key went in its header and not into the address.
	assert!(
		vt.starts_with("GET /vt/ip_addresses/8.8.8.8 HTTP/1.1 | "),
		"{vt}"
	);

	// An address the scans have not heard of, and the engines have not analysed.
	let args = IocCheckArgs {
		ioc: "8.8.8.4".to_string(),
	};
	let found = ioc_check_in(&args, &endpoints, &keyed()).await.unwrap();
	assert!(
		found.contains("Shodan InternetDB: nothing on record for this address\n")
			&& found.contains("VirusTotal: no analysis on record\n"),
		"{found}"
	);
}

#[tokio::test]
async fn a_refused_engine_never_shows_the_key_and_a_domain_or_hash_needs_one() {
	let (endpoints, _) = sources();
	let mut endpoints = endpoints;
	endpoints.virustotal = sibling(&endpoints.virustotal, "/vt-refused");
	let found = ioc_check_in(
		&IocCheckArgs {
			ioc: "8.8.8.8".to_string(),
		},
		&endpoints,
		&keyed(),
	)
	.await
	.unwrap();
	assert!(
		found.contains("VirusTotal: 127.0.0.1 answered 401")
			&& found.contains("Invalid key [key]"),
		"{found}"
	);
	assert!(!found.contains("FAKEVTKEY"), "{found}");

	for (ioc, wanted) in [
		("evil.example", "no source without a key screens a domain"),
		(
			"d41d8cd98f00b204e9800998ecf8427e",
			"a file hash is screened by VirusTotal alone",
		),
	] {
		let said = says(
			ioc_check_in(
				&IocCheckArgs {
					ioc: ioc.to_string(),
				},
				&endpoints,
				&Keys::default(),
			)
			.await,
		)
		.await;
		assert!(said.contains(wanted), "{said}");
		assert!(said.contains("set `virustotal` in [keys]"), "{said}");
	}
}

#[tokio::test]
async fn when_no_source_answers_the_call_fails_with_every_reason() {
	let (endpoints, _) = sources();
	let mut endpoints = endpoints;
	endpoints.kev = sibling(&endpoints.kev, "/kev-busy");
	endpoints.nvd = sibling(&endpoints.nvd, "/nvd-busy");
	endpoints.osv = sibling(&endpoints.osv, "/osv-refused");
	let said = says(
		ioc_check_in(
			&IocCheckArgs {
				ioc: "CVE-1999-0001".to_string(),
			},
			&endpoints,
			&Keys::default(),
		)
		.await,
	)
	.await;
	assert!(
			said.contains(
				"no source answered: CISA's known-exploited list: 127.0.0.1 answered 503: later; NVD: 127.0.0.1 answered 503: later; OSV: 127.0.0.1 answered 503: later"
			),
			"{said}"
		);

	// One source failing is said beside the others' answers, and an empty record is an answer.
	let (mut endpoints, _) = sources();
	endpoints.nvd = sibling(&endpoints.nvd, "/nvd-busy");
	let found = ioc_check_in(
		&IocCheckArgs {
			ioc: "CVE-2024-3094".to_string(),
		},
		&endpoints,
		&Keys::default(),
	)
	.await
	.unwrap();
	assert!(found.contains("known exploited: yes"), "{found}");
	assert!(
		found.contains("NVD: 127.0.0.1 answered 503: later\n"),
		"{found}"
	);
	assert!(found.contains("OSV: no record of this ID\n"), "{found}");
}

/// Live smoke, run by hand, with no key:
/// `cargo test --locked -- --ignored live_`
#[tokio::test]
#[ignore = "makes real network requests"]
async fn live_checks_without_a_key() {
	let endpoints = Endpoints::live();
	for ioc in ["CVE-2024-3094", "8.8.8.8", "cve-1999-0001"] {
		let args = IocCheckArgs {
			ioc: ioc.to_string(),
		};
		let found = ioc_check_in(&args, &endpoints, &Keys::default())
			.await
			.unwrap_or_else(|error| format!("(not answered) {error}"));
		eprintln!("--- {ioc}\n{found}");
	}
}
