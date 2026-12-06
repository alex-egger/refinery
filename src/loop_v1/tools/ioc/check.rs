//! `ioc_check`: what the public sources publish about one indicator, each source said by name,
//! with the address it was read from.

use futures::future;
use rig::tool::{Tool, ToolContext, ToolExecutionError};
use serde::Deserialize;
use serde_json::{Value, json};

use super::extract::{Indicator, indicator_of, unique};
use super::nvd::{catalog, cvss, kev_line, nvd, take};
use crate::loop_v1::tools::{
	dates, http,
	osint::cut,
	osint_lookup::{Endpoints, internetdb, under},
	xml,
};
use crate::loop_v1::{
	dotenv::Keys,
	keys::keys,
	memory::{date_of, now},
};

#[derive(Debug, Clone, Deserialize)]
pub struct IocCheckArgs {
	/// A CVE ID such as `CVE-2024-3094`, an IP address, a domain, or an MD5, SHA-1 or SHA-256 hash.
	pub ioc: String,
}

pub struct IocCheck;

impl Tool for IocCheck {
	const NAME: &'static str = "ioc_check";
	type Error = ToolExecutionError;
	type Args = IocCheckArgs;
	type Output = String;

	fn description(&self) -> String {
		"What the public sources publish about one indicator. A CVE: CISA's known-exploited list, the NVD record and the versions OSV says are fixed. An IP address: what Shodan's scanners heard. An address, a domain or a file hash with a VirusTotal key in [keys]: what its engines say. It reports what each source said and when; it does not say whether anything is safe."
			.to_string()
	}

	fn parameters(&self) -> Value {
		json!({"type":"object","required":["ioc"],"properties":{
			"ioc":{"type":"string","description":"A CVE ID, an IP address, a domain, or an MD5, SHA-1 or SHA-256 hash"}
		}})
	}

	async fn call(
		&self,
		_ctx: &mut ToolContext,
		args: Self::Args,
	) -> Result<String, Self::Error> {
		ioc_check_in(&args, &Endpoints::live(), &keys()).await
	}
}

/// The record NVD keeps.
async fn record(cve: &str, endpoints: &Endpoints) -> Result<String, ToolExecutionError> {
	let mut url = under(&endpoints.nvd, "")?;
	url.query_pairs_mut().append_pair("cveId", cve);
	let answer = nvd(&url).await?;
	if !answer.ok() {
		return Err(http::refused(&answer));
	}
	let value = http::json(&answer)?;
	let Some(cve) = value["vulnerabilities"]
		.as_array()
		.and_then(|items| items.first())
		.map(|item| &item["cve"])
	else {
		return Ok("NVD: no record of this ID".to_string());
	};
	let text = |key: &str| cve[key].as_str().unwrap_or("").trim().to_string();
	let mut out = format!(
		"NVD: published {} · last modified {} · status {}",
		date_of(&text("published")).unwrap_or(""),
		date_of(&text("lastModified")).unwrap_or(""),
		text("vulnStatus")
	);
	out.push_str(&cvss(cve));
	let weaknesses: Vec<&str> = cve["weaknesses"]
		.as_array()
		.into_iter()
		.flatten()
		.flat_map(|kind| kind["description"].as_array().into_iter().flatten())
		.filter_map(|description| description["value"].as_str())
		.take(4)
		.collect();
	if !weaknesses.is_empty() {
		out.push_str(&format!(" · {}", weaknesses.join(", ")));
	}
	out.push('\n');
	let description = cve["descriptions"]
		.as_array()
		.into_iter()
		.flatten()
		.find(|description| description["lang"] == "en")
		.and_then(|description| description["value"].as_str())
		.unwrap_or("");
	let first = description
		.lines()
		.find(|line| !line.trim().is_empty())
		.unwrap_or("");
	out.push_str(&format!("  {}\n", xml::one_line(&[cut(first, 400)])));
	let references: Vec<&str> = cve["references"]
		.as_array()
		.into_iter()
		.flatten()
		.filter_map(|reference| reference["url"].as_str())
		.collect();
	if !references.is_empty() {
		out.push_str(&format!(
			"  {} reference(s) · first {}\n",
			references.len(),
			references[0]
		));
	}
	Ok(out)
}

/// What OSV holds, and the versions it says are fixed.
async fn fixed(cve: &str, endpoints: &Endpoints) -> Result<String, ToolExecutionError> {
	let url = under(&endpoints.osv, &format!("/{cve}"))?;
	let answer = http::get(&url, "application/json", &[]).await?;
	if answer.status == 404 {
		return Ok("OSV: no record of this ID".to_string());
	}
	if !answer.ok() {
		return Err(http::refused(&answer));
	}
	let value = http::json(&answer)?;
	let mut fixed: Vec<String> = Vec::new();
	for affected in value["affected"].as_array().into_iter().flatten() {
		let package = affected["package"]["name"].as_str().unwrap_or("");
		for range in affected["ranges"].as_array().into_iter().flatten() {
			for event in range["events"].as_array().into_iter().flatten() {
				if let Some(version) = event["fixed"].as_str() {
					unique(
						&mut fixed,
						if package.is_empty() {
							version.to_string()
						} else {
							format!("{package} {version}")
						},
					);
				}
			}
		}
	}
	fixed.truncate(8);
	let aliases: Vec<&str> = value["aliases"]
		.as_array()
		.into_iter()
		.flatten()
		.filter_map(Value::as_str)
		.take(4)
		.collect();
	let mut out = format!(
		"OSV: published {}",
		date_of(value["published"].as_str().unwrap_or("")).unwrap_or("")
	);
	if let Some(summary) = value["summary"]
		.as_str()
		.filter(|summary| !summary.is_empty())
	{
		out.push_str(&format!(" · {}", cut(summary, 160)));
	}
	if !aliases.is_empty() {
		out.push_str(&format!(" · alias {}", aliases.join(", ")));
	}
	out.push_str(&format!(
		" · fixed in: {}",
		if fixed.is_empty() {
			"(no fixed version named)".to_string()
		} else {
			fixed.join(", ")
		}
	));
	Ok(out)
}

/// What VirusTotal's engines say of what is at `tail` under its API. It needs a key.
async fn engines(
	tail: &str,
	endpoints: &Endpoints,
	keys: &Keys,
) -> Result<String, ToolExecutionError> {
	let Some(key) = keys.get("virustotal") else {
		return Err(ToolExecutionError::other(
			"VirusTotal needs a key: set `virustotal` in [keys] in the configuration",
		));
	};
	let url = under(&endpoints.virustotal, tail)?;
	let answered = async {
		let answer = http::get(&url, "application/json", &[("x-apikey", key)]).await?;
		if !answer.ok() {
			return Err(http::refused(&answer));
		}
		http::json(&answer)
	}
	.await
	.map_err(|error| ToolExecutionError::other(keys.redact(&error.to_string())))?;
	let attributes = &answered["data"]["attributes"];
	let stats = &attributes["last_analysis_stats"];
	let number = |name: &str| stats[name].as_u64().unwrap_or(0);
	let total: u64 = [
		"harmless",
		"malicious",
		"suspicious",
		"undetected",
		"timeout",
		"failure",
	]
	.iter()
	.map(|name| number(name))
	.sum();
	if total == 0 {
		return Ok("VirusTotal: no analysis on record".to_string());
	}
	Ok(format!(
		"VirusTotal: {} of {total} engines call it malicious, {} suspicious · last analyzed {} · reputation {}",
		number("malicious"),
		number("suspicious"),
		attributes["last_analysis_date"]
			.as_i64()
			.map(dates::stamp)
			.unwrap_or_default(),
		attributes["reputation"]
	))
}

/// What each source answered, as lines. `Err` when not one of them did.
async fn checked(
	indicator: &Indicator,
	endpoints: &Endpoints,
	keys: &Keys,
) -> Result<String, ToolExecutionError> {
	let mut out = String::new();
	let mut failures: Vec<String> = Vec::new();
	let urls: Vec<String> = match indicator {
		Indicator::Cve(cve) => {
			let (list, nvd_record, osv) = future::join3(
				exploited(cve, endpoints),
				record(cve, endpoints),
				fixed(cve, endpoints),
			)
			.await;
			take(&mut out, &mut failures, "CISA's known-exploited list", list);
			take(&mut out, &mut failures, "NVD", nvd_record);
			take(&mut out, &mut failures, "OSV", osv);
			vec![
				endpoints.kev.clone(),
				format!("{}?cveId={cve}", endpoints.nvd),
				format!("{}/{cve}", endpoints.osv),
			]
		}
		Indicator::Ip(ip) => {
			let scan = internetdb(ip, endpoints).await.map(|scan| {
				format!(
					"Shodan InternetDB: {}",
					scan.map(|scan| scan.said())
						.unwrap_or_else(|| "nothing on record for this address".to_string())
				)
			});
			take(&mut out, &mut failures, "Shodan InternetDB", scan);
			// With no key the engines are not asked, and the answer says so.
			if let Some(tail) = keys
				.get("virustotal")
				.map(|_| format!("/ip_addresses/{ip}"))
			{
				take(
					&mut out,
					&mut failures,
					"VirusTotal",
					engines(&tail, endpoints, keys).await,
				);
			} else {
				out.push_str(
					"VirusTotal: not asked (no key: set `virustotal` in [keys] for engine results)\n",
				);
			}
			vec![format!(
				"{}/{ip}",
				endpoints.internetdb.trim_end_matches('/')
			)]
		}
		Indicator::Domain(domain) => {
			take(
				&mut out,
				&mut failures,
				"VirusTotal",
				engines(&format!("/domains/{domain}"), endpoints, keys).await,
			);
			vec![format!("{}/domains/{domain}", endpoints.virustotal)]
		}
		Indicator::Hash(_, hash) => {
			take(
				&mut out,
				&mut failures,
				"VirusTotal",
				engines(&format!("/files/{hash}"), endpoints, keys).await,
			);
			vec![format!("{}/files/{hash}", endpoints.virustotal)]
		}
	};
	if out.is_empty() {
		return Err(ToolExecutionError::other(format!(
			"no source answered: {}",
			failures.join("; ")
		)));
	}
	for failure in &failures {
		out.push_str(failure);
		out.push('\n');
	}
	out.push_str(&format!("urls: {}\n", urls.join(" · ")));
	Ok(out)
}

/// What the known-exploited list says of a CVE.
async fn exploited(cve: &str, endpoints: &Endpoints) -> Result<String, ToolExecutionError> {
	let kev = catalog(endpoints).await?;
	Ok(kev_line(cve, &kev))
}

pub async fn ioc_check_in(
	args: &IocCheckArgs,
	endpoints: &Endpoints,
	keys: &Keys,
) -> Result<String, ToolExecutionError> {
	let indicator = indicator_of(&args.ioc)?;
	// A domain or a file hash has the engines alone, so without a key there is nothing to ask.
	if keys.get("virustotal").is_none() {
		match &indicator {
			Indicator::Domain(domain) => {
				return Err(ToolExecutionError::other(format!(
					"no source without a key screens a domain: set `virustotal` in [keys] for \
					 VirusTotal's engines; dns_lookup, rdap_lookup, cert_history and tls_cert say what a \
					 name publishes ({domain})"
				)));
			}
			Indicator::Hash(kind, hash) => {
				return Err(ToolExecutionError::other(format!(
					"a file hash is screened by VirusTotal alone among these sources, which needs a \
					 key: set `virustotal` in [keys] ({kind} {hash})"
				)));
			}
			_ => {}
		}
	}
	let said = checked(&indicator, endpoints, keys).await?;
	Ok(format!(
		"ioc_check: {} · {} · asked {} · what each source published, with its date; a list that does not name it is not a finding of safety\n{said}",
		indicator.shown(),
		indicator.kind(),
		now()
	))
}

#[cfg(test)]
mod tests {
	use std::time::Instant;

	use super::super::nvd::NVD_PAUSE;
	use super::*;
	use crate::loop_v1::tools::http::standin::{self, Seen};
	use url::Url;

	const KEV: &str = r#"{"title":"CISA Catalog of Known Exploited Vulnerabilities","catalogVersion":"2026.12.04","count":2,"vulnerabilities":[
{"cveID":"CVE-2024-3094","vendorProject":"XZ","product":"XZ Utils","vulnerabilityName":"XZ Utils Malicious Code Vulnerability","dateAdded":"2024-04-04T00:00:00.0000Z","shortDescription":"Malicious code.","requiredAction":"Apply updates.","dueDate":"2024-04-25T00:00:00.0000Z","knownRansomwareCampaignUse":"Known","notes":""},
{"cveID":"CVE-2025-2222","vendorProject":"Example","product":"Gateway","vulnerabilityName":"Example Gateway Injection Vulnerability","dateAdded":"2025-02-01T00:00:00.0000Z","dueDate":"2025-02-22T00:00:00.0000Z","knownRansomwareCampaignUse":"Unknown"}
]}"#;

	const NVD: &str = r#"{"resultsPerPage":1,"startIndex":0,"totalResults":1,"format":"NVD_CVE","version":"2.0","timestamp":"2026-12-05T19:01:52.626","vulnerabilities":[{"cve":{"id":"CVE-2024-3094","sourceIdentifier":"secalert@redhat.com","published":"2024-03-29T17:15:21.150","lastModified":"2026-11-23T14:17:21.190","vulnStatus":"Modified","descriptions":[{"lang":"en","value":"Malicious code was discovered in the upstream tarballs of xz, starting with version 5.6.0. \r\nThrough a series of complex obfuscations, the liblzma build process extracts a prebuilt file."},{"lang":"es","value":"Se descubrió código malicioso."}],"metrics":{"cvssMetricV31":[{"source":"secalert@redhat.com","type":"Secondary","cvssData":{"version":"3.1","vectorString":"CVSS:3.1/AV:N/AC:L/PR:N/UI:N/S:C/C:H/I:H/A:H","baseScore":10.0,"baseSeverity":"CRITICAL"},"exploitabilityScore":3.9,"impactScore":5.9},{"source":"nvd@nist.gov","type":"Primary","cvssData":{"version":"3.1","vectorString":"CVSS:3.1/AV:N/AC:L/PR:N/UI:N/S:C/C:H/I:H/A:H","baseScore":10.0,"baseSeverity":"CRITICAL"}}]},"weaknesses":[{"description":[{"lang":"en","value":"CWE-506"}]}],"references":[{"url":"https://access.redhat.com/security/cve/CVE-2024-3094","source":"secalert@redhat.com"},{"url":"http://www.openwall.com/lists/oss-security/2024/03/29/10","source":"credential@vulnerability.org"}],"cveTags":[]}}]}"#;

	const NVD_EMPTY: &str = r#"{"resultsPerPage":0,"startIndex":0,"totalResults":0,"format":"NVD_CVE","version":"2.0","timestamp":"2026-12-05T19:01:52.826","vulnerabilities":[]}"#;

	const OSV: &str = r#"{"id":"CVE-2025-1111","summary":"Example Gateway: injected commands","details":"Long.","aliases":["GHSA-xxxx-yyyy-zzzz"],"published":"2025-01-20T10:00:00.000Z","modified":"2026-01-01T00:00:00Z","affected":[{"package":{"ecosystem":"Go","name":"github.com/example/gateway"},"ranges":[{"type":"SEMVER","events":[{"introduced":"0"},{"fixed":"1.4.2"}]},{"type":"GIT","repo":"https://github.com/example/gateway","events":[{"introduced":"0"},{"fixed":"a1b2c3"}]}]},{"package":null,"ranges":[{"type":"GIT","events":[{"introduced":"2d7d862"},{"last_affected":"fd1b975"}]}]}],"references":[{"type":"WEB","url":"https://example.test/advisory"}]}"#;

	const ENGINES: &str = r#"{"data":{"id":"8.8.8.8","type":"ip_address","attributes":{"last_analysis_stats":{"harmless":90,"malicious":3,"suspicious":1,"undetected":0,"timeout":0,"failure":0},"last_analysis_date":1767225600,"reputation":0}}}"#;

	const NO_ANALYSIS: &str = r#"{"data":{"id":"8.8.8.4","type":"ip_address","attributes":{"last_analysis_stats":{}}}}"#;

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
}
