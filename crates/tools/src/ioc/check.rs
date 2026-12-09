//! `ioc_check`: what the public sources publish about one indicator, each source said by name,
//! with the address it was read from.

use futures::future;
use refinery_base::tool_impl;
use rig::tool::ToolExecutionError;
use serde::Deserialize;
use serde_json::{Value, json};

use super::extract::{Indicator, indicator_of, unique};
use super::nvd::{catalog, cvss, kev_line, nvd, take};
use crate::{
	dates, http,
	osint::cut,
	osint_lookup::{Endpoints, internetdb, under},
	xml,
};
use refinery_base::dotenv::Keys;
use refinery_base::keys::keys;
use refinery_memory::{date_of, now};

#[derive(Debug, Clone, Deserialize)]
pub struct IocCheckArgs {
	/// A CVE ID such as `CVE-2024-3094`, an IP address, a domain, or an MD5, SHA-1 or SHA-256 hash.
	pub ioc: String,
}

pub struct IocCheck;

tool_impl! {
	IocCheck {
		name: "ioc_check",
		args: IocCheckArgs,
		description: "What the public sources publish about one indicator. A CVE: CISA's known-exploited list, the NVD record and the versions OSV says are fixed. An IP address: what Shodan's scanners heard. An address, a domain or a file hash with a VirusTotal key in [keys]: what its engines say. It reports what each source said and when; it does not say whether anything is safe.",
		parameters: json!({"type":"object","required":["ioc"],"properties":{
					"ioc":{"type":"string","description":"A CVE ID, an IP address, a domain, or an MD5, SHA-1 or SHA-256 hash"}
				}}),
		call: args => ioc_check_in(&args, &Endpoints::live(), &keys()).await,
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
mod tests;
