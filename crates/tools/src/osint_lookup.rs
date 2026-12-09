//! `rdap_lookup`, `cert_history` and `host_profile`: who a name, a network and an address are
//! registered to, as the registries, the certificate logs and the scanners publish it.
//!
//! An answer says which source gave it and when. It is not a source: each ends with the address
//! it was read from, for `web_fetch` to keep as one.
//!
//! One file a tool, under this one: `rdap`, `cert_history` and `host_profile`, with the
//! addresses (`Endpoints`), `under`, `host_of`, `route_of` and `domain` here.

use url::Url;

use rig::tool::ToolExecutionError;

use super::osint::validate_domain;

mod cert_history;
mod host_profile;
mod rdap;

pub use cert_history::CertHistory;
pub use host_profile::HostProfile;
pub(super) use host_profile::internetdb;
pub use rdap::RdapLookup;

/// Where each source is asked. The real one; a test gives its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoints {
	pub rdap: String,
	pub certspotter: String,
	pub internetdb: String,
	pub ripestat: String,
	pub nvd: String,
	pub kev: String,
	pub osv: String,
	pub virustotal: String,
}

impl Endpoints {
	pub fn live() -> Self {
		Self {
			rdap: "https://rdap.org".to_string(),
			certspotter: "https://api.certspotter.com/v1/issuances".to_string(),
			internetdb: "https://internetdb.shodan.io".to_string(),
			ripestat: "https://stat.ripe.net/data/prefix-overview/data.json".to_string(),
			nvd: "https://services.nvd.nist.gov/rest/json/cves/2.0".to_string(),
			kev: "https://www.cisa.gov/sites/default/files/feeds/known_exploited_vulnerabilities.json".to_string(),
			osv: "https://api.osv.dev/v1/vulns".to_string(),
			virustotal: "https://www.virustotal.com/api/v3".to_string(),
		}
	}
}

/// `base` with `tail` under its path.
pub(super) fn under(base: &str, tail: &str) -> Result<Url, ToolExecutionError> {
	let mut url = Url::parse(base)
		.map_err(|e| ToolExecutionError::other(format!("invalid address: {e}")))?;
	let mut path = url.path().trim_end_matches('/').to_string();
	path.push_str(tail);
	url.set_path(&path);
	Ok(url)
}

/// The host an address names, or the address when it is not one.
pub(super) fn host_of(address: &str) -> &str {
	let rest = address.split_once("://").map_or(address, |(_, rest)| rest);
	let authority = rest.split(['/', '?', '#']).next().unwrap_or(rest);
	let authority = authority
		.rsplit_once('@')
		.map_or(authority, |(_, host)| host);
	if authority.starts_with('[') {
		authority
			.split_once(']')
			.map_or(authority, |(host, _)| host)
	} else {
		authority
			.split_once(':')
			.map_or(authority, |(host, _)| host)
	}
}

/// `asked a.com`, or `a.com → b.org` when the first sent the call on.
pub(super) fn route_of(asked: &str, answered: &str) -> String {
	let (from, to) = (host_of(asked), host_of(answered));
	if from == to {
		format!("asked {from}")
	} else {
		format!("asked {from} → {to}")
	}
}

/// A domain as it is registered: small letters, no final dot, no scheme.
pub(super) fn domain(raw: &str) -> Result<String, ToolExecutionError> {
	Ok(validate_domain(raw)?
		.trim_end_matches('.')
		.to_ascii_lowercase())
}

#[cfg(test)]
mod tests;
