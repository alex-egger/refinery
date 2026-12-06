//! `cert_history`: the certificates logged for a domain, with its subdomains, from Cert
//! Spotter's read of the certificate logs.

use rig::tool::{Tool, ToolContext, ToolExecutionError};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{Endpoints, domain, rdap::joined, under};
use crate::loop_v1::memory::{date_of, now};
use crate::loop_v1::tools::{http, osint::cut};

/// The most issuances one call shows unless asked for fewer.
const DEFAULT_ISSUANCES: usize = 20;
/// The most one call shows.
const MAX_ISSUANCES: usize = 100;
/// The most distinct names and issuers one call names.
const NAMES_SHOWN: usize = 40;
const ISSUERS_SHOWN: usize = 5;

#[derive(Debug, Clone, Deserialize)]
pub struct CertHistoryArgs {
	/// A domain such as `example.com`. Its subdomains are included.
	pub domain: String,
	/// The most issuances to show: 20 unless asked, 100 at most.
	#[serde(default)]
	pub limit: Option<usize>,
}

pub struct CertHistory;

impl Tool for CertHistory {
	const NAME: &'static str = "cert_history";
	type Error = ToolExecutionError;
	type Args = CertHistoryArgs;
	type Output = String;

	fn description(&self) -> String {
		"The certificates logged for a domain, with its subdomains, from Cert Spotter's read of the certificate logs: when each was issued and ends, the names on it, who issued it. A name on a certificate is a name someone asked a CA to sign."
			.to_string()
	}

	fn parameters(&self) -> Value {
		json!({"type":"object","required":["domain"],"properties":{
			"domain":{"type":"string","description":"A domain such as example.com; its subdomains are included"},
			"limit":{"type":"integer","description":"The most issuances to show (default 20, max 100)"}
		}})
	}

	async fn call(
		&self,
		_ctx: &mut ToolContext,
		args: Self::Args,
	) -> Result<String, Self::Error> {
		cert_history_in(&args, &Endpoints::live()).await
	}
}

#[derive(Debug, Clone, Default, Deserialize)]
struct Issuance {
	#[serde(default)]
	dns_names: Vec<String>,
	#[serde(default)]
	issuer: Option<Issuer>,
	#[serde(default)]
	not_before: String,
	#[serde(default)]
	not_after: String,
	#[serde(default)]
	revoked: Option<bool>,
	#[serde(default)]
	cert_sha256: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
struct Issuer {
	#[serde(default)]
	friendly_name: String,
	#[serde(default)]
	name: String,
}

impl Issuer {
	/// Its name as the log gives it: a friendly one, else the common name of its own.
	fn shown(&self) -> String {
		if !self.friendly_name.is_empty() {
			return cut(&self.friendly_name, 48);
		}
		let common = self
			.name
			.split(',')
			.find_map(|part| part.trim().strip_prefix("CN="))
			.unwrap_or("");
		cut(common, 48)
	}
}

pub async fn cert_history_in(
	args: &CertHistoryArgs,
	endpoints: &Endpoints,
) -> Result<String, ToolExecutionError> {
	let domain = domain(&args.domain)?;
	let mut url = under(&endpoints.certspotter, "")?;
	url.query_pairs_mut()
		.append_pair("domain", &domain)
		.append_pair("include_subdomains", "true")
		.append_pair("expand", "dns_names")
		.append_pair("expand", "issuer");
	let answer = http::get(&url, "application/json", &[]).await?;
	if !answer.ok() {
		return Err(http::refused(&answer));
	}
	if answer.truncated {
		return Err(ToolExecutionError::other(format!(
			"Cert Spotter's answer for {domain} was longer than the {} MiB this tool reads: the name has more \
						 issuances than one answer holds",
			http::CAP / (1024 * 1024)
		)));
	}
	let value = http::json(&answer)?;
	let mut issuances: Vec<Issuance> = serde_json::from_value(value).map_err(|error| {
		ToolExecutionError::other(format!("the answer is not Cert Spotter's shape: {error}"))
	})?;
	// The log gives them oldest first; a reader wants the newest.
	issuances.sort_by(|a, b| b.not_before.cmp(&a.not_before));
	let total = issuances.len();
	let shown = args.limit.unwrap_or(DEFAULT_ISSUANCES).min(MAX_ISSUANCES);
	let mut out = format!(
		"cert_history: {domain} · Cert Spotter · asked {} · {total} issuance(s), newest first, {} shown\n",
		now(),
		total.min(shown)
	);
	if total == 0 {
		out.push_str("no issuance is logged for this name in the logs Cert Spotter reads\n");
	} else {
		let mut names: Vec<String> = Vec::new();
		let mut issuers: Vec<(String, usize)> = Vec::new();
		let mut revoked = 0usize;
		for issuance in &issuances {
			for name in &issuance.dns_names {
				if names.len() < NAMES_SHOWN && !names.contains(name) {
					names.push(name.clone());
				}
			}
			if issuance.revoked == Some(true) {
				revoked += 1;
			}
			let issuer = issuance
				.issuer
				.as_ref()
				.map(Issuer::shown)
				.unwrap_or_default();
			match issuers.iter_mut().find(|(found, _)| *found == issuer) {
				Some((_, count)) => *count += 1,
				None => issuers.push((issuer, 1)),
			}
		}
		issuers.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
		joined(&mut out, "names", &names);
		let said: Vec<String> = issuers
			.iter()
			.take(ISSUERS_SHOWN)
			.map(|(issuer, count)| {
				format!(
					"{} ({count})",
					if issuer.is_empty() {
						"(issuer not named)"
					} else {
						issuer
					}
				)
			})
			.collect();
		joined(&mut out, "issuers", &said);
		let latest = issuances[0].not_before.as_str();
		let first = issuances[total - 1].not_before.as_str();
		out.push_str(&format!(
			"first not_before {} · latest not_before {} · revoked: {revoked}\n",
			date_of(first).unwrap_or(""),
			date_of(latest).unwrap_or("")
		));
		for (at, issuance) in issuances.iter().take(shown).enumerate() {
			let mut named: Vec<&str> = Vec::new();
			for name in &issuance.dns_names {
				if named.len() == 6 {
					named.push("+more");
					break;
				}
				named.push(name);
			}
			out.push_str(&format!(
				"{}. {} → {}  {}  {}  {}  sha256 {}\n",
				at + 1,
				date_of(&issuance.not_before).unwrap_or(""),
				date_of(&issuance.not_after).unwrap_or(""),
				if issuance.revoked == Some(true) {
					"revoked"
				} else {
					"ok"
				},
				named.join(", "),
				issuance
					.issuer
					.as_ref()
					.map(Issuer::shown)
					.unwrap_or_default(),
				cut(&issuance.cert_sha256, 16)
			));
		}
		if total > shown {
			out.push_str(&format!(
				"[... {} earlier issuance(s) not shown; ask with a larger limit]\n",
				total - shown
			));
		}
	}
	out.push_str(&format!("url: {url}\n"));
	out.push_str(
		"a name in a certificate is a name someone asked a CA to sign; it does not say who runs the host\n",
	);
	Ok(out)
}

#[cfg(test)]
mod tests {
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
}
