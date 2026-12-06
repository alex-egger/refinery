//! Tests for `advisory_lookup`: by ID and by words, from stand-ins of the two sources, and what
//! it says when a source or an argument is wrong.

use super::nvd::{last_page, newest_first};
use super::render::{cpe, span};
use super::*;
use crate::loop_v1::tools::http::standin;

const RECORD: &str = r#"{"resultsPerPage":1,"startIndex":0,"totalResults":1,"format":"NVD_CVE","version":"2.0","vulnerabilities":[{"cve":{
"id":"CVE-2024-3094","sourceIdentifier":"secalert@redhat.com","published":"2024-03-29T17:15:22.000","lastModified":"2025-11-01T00:00:00.000","vulnStatus":"Modified","cveTags":[],
"descriptions":[{"lang":"en","value":"XZ Utils prior to 5.6.1 contain a backdoor.\n\nA second paragraph, not shown by a first line."}],
"metrics":{"cvssMetricV31":[{"type":"Primary","source":"security@openvpn.org","cvssData":{"version":"3.1","vectorString":"CVSS:3.1/AV:N/AC:L/PR:N/UI:N/S:C/C:H/I:H/A:H","baseScore":10.0,"baseSeverity":"CRITICAL"}}]},
"weaknesses":[{"description":[{"lang":"en","value":"CWE-502"}]}],
"configurations":[{"nodes":[{"operator":"OR","negate":false,"cpeMatch":[
{"vulnerable":true,"criteria":"cpe:2.3:a:tukaani:xz:5.6.0:*:*:*:*:*:*:*","matchCriteriaId":"X"},
{"vulnerable":true,"criteria":"cpe:2.3:a:tukaani:xz:5.6.1:*:*:*:*:*:*:*","matchCriteriaId":"X2"},
{"vulnerable":true,"criteria":"cpe:2.3:a:fortinet:fortios:7.4.3:*:*:*:*:*:*:*","versionStartIncluding":"7.0.0","versionEndExcluding":"7.4.7","matchCriteriaId":"Y"},
{"vulnerable":false,"criteria":"cpe:2.3:o:redhat:enterprise_linux:10:*:*:*:*:*:*:*","matchCriteriaId":"Z"}]}]}],
"references":[
{"url":"https://access.redhat.com/security/cve/CVE-2024-3094","source":"secalert@redhat.com","tags":["Third Party Advisory"]},
{"url":"https://github.com/tukaani-project/xz/commit/1feda5f0","source":"x","tags":["Patch"]},
{"url":"https://nvd.nist.gov/vuln/detail","source":"x"},
{"url":"https://github.com/tukaani-project/xz/commit/1feda5f0","source":"another@cve.example","tags":["Patch"]},
{"url":"https://www.cisa.gov/news-events/cisa-bulletins/sb24-100","source":"x","tags":["US Government Resource"]}
]}}]}"#;

const CATALOG: &str = r#"{"title":"CISA Catalog of Known Exploited Vulnerabilities","catalogVersion":"1.0.0","dateReleased":"2026-12-05T00:00:00.000","count":2,"vulnerabilities":[
{"cveID":"CVE-2024-55591","vendorProject":"Fortinet","product":"FortiOS","vulnerabilityName":"Fortinet FortiOS Authentication Bypass Using Alternate Path or Channel","dateAdded":"2025-01-14","dueDate":"2025-02-04","knownRansomwareCampaignUse":"Known","notes":"https://www.cisa.gov/known-exploited-vulnerabilities-catalog"},
{"cveID":"CVE-2024-3094","vendorProject":"Tukaani","product":"XZ","vulnerabilityName":"XZ Tools Malicious Code","dateAdded":"2024-03-29","dueDate":"2024-04-22","knownRansomwareCampaignUse":"Unknown","notes":"https://www.cisa.gov/known-exploited-vulnerabilities-catalog"}]}"#;

fn endpoints(base: &str) -> Endpoints {
	Endpoints {
		nvd: format!("{base}/nvd"),
		kev: format!("{base}/kev"),
		..Endpoints::live()
	}
}

fn sources(nvd: standin::Route, kev: Option<standin::Route>) -> Endpoints {
	let mut routes = vec![nvd];
	routes.extend(kev);
	let (base, _seen) = standin::serve(routes);
	endpoints(&base)
}

fn ask(
	id: Option<&str>,
	keyword: Option<&str>,
	source: Option<&str>,
	days: Option<u32>,
) -> AdvisoryLookupArgs {
	AdvisoryLookupArgs {
		id: id.map(str::to_string),
		keyword: keyword.map(str::to_string),
		source: source.map(str::to_string),
		days,
		limit: None,
	}
}

#[tokio::test]
async fn an_id_reads_the_catalog_and_the_record() {
	let endpoints = sources(
		standin::route("/nvd", 200, "application/json", RECORD),
		Some(standin::route("/kev", 200, "application/json", CATALOG)),
	);
	let out = advisory_lookup_in(
		&ask(Some(" cve-2024-3094 "), None, None, None),
		&endpoints,
		1_767_657_600,
	)
	.await
	.unwrap_or_else(|error| panic!("{error}"));
	assert!(
		out.starts_with("advisory_lookup: CVE-2024-3094 · asked ")
			&& out.contains(" · NVD and CISA's known-exploited list\n"),
		"{out}"
	);
	assert!(
		out.contains(
			"known exploited: yes · on CISA's known-exploited list since 2024-03-29 · federal \
				 action due 2024-04-22 · ransomware use: Unknown · Tukaani XZ: XZ Tools Malicious Code\n"
		),
		"{out}"
	);
	assert!(
		out.contains(
			"NVD: published 2024-03-29 · last modified 2025-11-01 · status Modified · CVSS 3.1 \
				 10.0 CRITICAL · CVSS:3.1/AV:N/AC:L/PR:N/UI:N/S:C/C:H/I:H/A:H · CWE-502\n  XZ Utils \
				 prior to 5.6.1 contain a backdoor.\n"
		),
		"{out}"
	);
	assert!(
		out.contains(
			"  products NVD's configuration names:\n    tukaani xz · 5.6.0\n    tukaani xz · \
				 5.6.1\n    fortinet fortios · 7.0.0 to before 7.4.7\n  the ranges end before: 7.4.7\n"
		),
		"{out}"
	);
	// The patch and the government's notice come before a third party's, in NVD's own order
	// within a rank; one with no tag comes last.
	let patch = out
		.find("    Patch: https://github.com")
		.expect("the patch");
	let bulletin = out
		.find("    US Government Resource:")
		.expect("the bulletin");
	let third = out
		.find("    Third Party Advisory:")
		.expect("the third party");
	let plain = out
		.find("    https://nvd.nist.gov/vuln/detail")
		.expect("the plain");
	assert!(patch < third && bulletin < third && third < plain, "{out}");
	// Two sources gave the patch's address: it is shown once.
	assert_eq!(
		out.matches("https://github.com/tukaani-project/xz/commit/1feda5f0")
			.count(),
		1,
		"{out}"
	);
}

#[tokio::test]
async fn words_read_the_catalog_and_the_newest_of_nvd() {
	let endpoints = sources(
		standin::route("/nvd", 200, "application/json", RECORD),
		Some(standin::route("/kev", 200, "application/json", CATALOG)),
	);
	let args = AdvisoryLookupArgs {
		days: Some(30),
		limit: Some(3),
		..ask(None, Some("fortios"), None, None)
	};
	let out = advisory_lookup_in(&args, &endpoints, 1_767_657_600)
		.await
		.unwrap_or_else(|error| panic!("{error}"));
	// 1_767_657_600 is 2026-01-06T00:00:00Z; thirty days before is 2025-12-07.
	assert!(
		out.starts_with(
			"advisory_lookup: \"fortios\" · NVD asked for what it published since 2025-12-07 (30 \
				 days) · asked "
		),
		"{out}"
	);
	assert!(
		out.contains(
			"CISA's known-exploited list: 1 of its 2 entries hold every word, whatever their date; * \
				 below is on it\n"
		),
		"{out}"
	);
	assert!(
		out.contains(
			"1. CVE-2024-55591 · Fortinet FortiOS · added 2025-01-14 · federal action due \
				 2025-02-04 · ransomware use: Known\n   Fortinet FortiOS Authentication Bypass Using \
				 Alternate Path or Channel\n"
		),
		"{out}"
	);
	// The record is on the catalog, so it is marked.
	assert!(
			out.contains("NVD: 1 published with every word in the window; * is on the known-exploited list\n1. * CVE-2024-3094 · published 2024-03-29 · status Modified · CVSS 3.1"),
			"{out}"
		);
}

#[tokio::test]
async fn a_source_alone_answers_alone_and_a_failure_is_named() {
	let endpoints = sources(
		standin::route(
			"/nvd",
			403,
			"application/json",
			"{\"error\":\"RATE_LIMIT\"}",
		),
		Some(standin::route("/kev", 500, "text/plain", "later")),
	);
	let said =
		advisory_lookup_in(&ask(Some("CVE-2024-3094"), None, None, None), &endpoints, 0)
			.await
			.expect_err("nothing answered");
	let said = said.to_string();
	assert!(
		said.contains("CISA's known-exploited list could not be read: "),
		"{said}"
	);
	assert!(said.contains("NVD is limiting this address"), "{said}");
	// NVD alone, when it is limiting.
	let said = advisory_lookup_in(
		&ask(Some("CVE-2024-3094"), None, Some("nvd"), None),
		&endpoints,
		0,
	)
	.await
	.expect_err("limited");
	assert!(
		said.to_string()
			.contains("NVD is limiting this address: without a key"),
		"{said}"
	);
	// The catalog alone answers with its own line and no record.
	let endpoints = sources(
		standin::route("/nvd", 500, "text/plain", "later"),
		Some(standin::route("/kev", 200, "application/json", CATALOG)),
	);
	let out = advisory_lookup_in(
		&ask(Some("CVE-2024-9999"), None, Some("kev"), None),
		&endpoints,
		0,
	)
	.await
	.unwrap_or_else(|error| panic!("{error}"));
	assert!(
		out.contains(
			"known exploited: not on CISA's known-exploited list (catalog 1.0.0, 2 entries)"
		),
		"{out}"
	);
	assert!(!out.contains("NVD:"), "{out}");
}

#[tokio::test]
async fn what_cannot_be_asked_says_what_to_give() {
	let endpoints = &sources(standin::route("/nvd", 500, "text/plain", "later"), None);
	let said = |args: AdvisoryLookupArgs| async move {
		advisory_lookup_in(&args, endpoints, 0)
			.await
			.expect_err("refused")
			.to_string()
	};
	let both = ask(Some("CVE-2024-3094"), Some("xz"), None, None);
	assert!(
		said(both)
			.await
			.contains("give `id` or `keyword`, not both")
	);
	let none = ask(None, None, None, None);
	assert!(
		said(none)
			.await
			.contains("give a CVE ID in `id`, or words in `keyword`")
	);
	let id = ask(Some("CVE-2024-30"), None, None, None);
	assert!(said(id).await.contains("`CVE-2024-30` is not a CVE ID"));
	let keyword = ask(None, Some("for*"), None, None);
	assert!(
		said(keyword)
			.await
			.contains("NVD reads a wildcard or a quote")
	);
	let source = ask(Some("CVE-2024-3094"), None, Some("mitre"), None);
	assert!(
		said(source)
			.await
			.contains("`mitre` is not a source: both, nvd or kev")
	);
	let days = ask(None, Some("xz"), None, Some(121));
	assert!(
		said(days)
			.await
			.contains("days must be 1..=120: NVD refuses a longer window, not 121")
	);
	let limit = AdvisoryLookupArgs {
		limit: Some(51),
		..ask(None, Some("xz"), None, None)
	};
	assert!(said(limit).await.contains("limit must be 1..=50, not 51"));
}

#[test]
fn a_long_list_is_asked_for_its_last_page_and_shown_newest_first() {
	assert_eq!(last_page(10, 10), None);
	assert_eq!(last_page(3, 10), None);
	assert_eq!(last_page(45, 10), Some(35));
	let mut cves = vec![
		json!({"id": "A", "published": "2026-09-08T00:00:00.000"}),
		json!({"id": "C", "published": "2026-11-10T00:00:00.000"}),
		json!({"id": "B", "published": "2026-10-13T00:00:00.000"}),
	];
	newest_first(&mut cves);
	let ids: Vec<&str> = cves.iter().map(|cve| cve["id"].as_str().unwrap()).collect();
	assert_eq!(ids, ["C", "B", "A"]);
	assert_eq!(
		cpe("cpe:2.3:a:tukaani:xz:5.6.0:*:*:*:*:*:*:*"),
		Some(("tukaani", "xz"))
	);
	assert_eq!(cpe("not a cpe"), None);
}

#[test]
fn a_match_is_read_as_the_range_it_gives() {
	let range = json!({"criteria":"cpe:2.3:a:fortinet:fortios:7.4.3:*:*:*:*:*:*:*","versionStartIncluding":"7.0.0","versionEndExcluding":"7.4.7"});
	assert_eq!(span(&range), "7.0.0 to before 7.4.7");
	let end = json!({"criteria":"cpe:2.3:a:fortinet:fortios:7.4.3:*:*:*:*:*:*:*","versionEndIncluding":"7.4.7"});
	assert_eq!(span(&end), "up to 7.4.7");
	let one = json!({"criteria":"cpe:2.3:a:tukaani:xz:5.6.0:*:*:*:*:*:*:*"});
	assert_eq!(span(&one), "5.6.0");
	let any = json!({"criteria":"cpe:2.3:a:tukaani:xz:*:*:*:*:*:*:*"});
	assert_eq!(span(&any), "any version");
}

#[ignore = "makes real network requests"]
#[tokio::test]
async fn live_advisory_lookup() {
	for args in [
		ask(Some("CVE-2024-3094"), None, None, None),
		ask(None, Some("fortios"), None, Some(90)),
	] {
		let out = advisory_lookup_in(&args, &Endpoints::live(), unix_now())
			.await
			.unwrap_or_else(|error| panic!("{error}"));
		println!("{out}");
	}
}
