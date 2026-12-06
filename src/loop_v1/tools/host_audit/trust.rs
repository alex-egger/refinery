//! The `trust` layer: certificate anchors added by hand, the `/etc/hosts` lines that are not
//! this machine, the nameservers, and the proxy and certificate variables of this process.
//!
//! This harness sends keys over TLS, so a root certificate nobody remembers adding is the
//! first thing to name. The environment is never enumerated: only the named proxy and
//! certificate variables are read, and any user and password in a proxy's address is cut out.
//! A variable that turns TLS verification off is a finding of its own.

use std::path::Path;

use super::common::{Layer, cut_credentials};

/// The certificate anchor places a system administrator adds to by hand: the drop-in
/// directories of the two certificate trust toolkits, and the one `update-ca-certificates`
/// reads. Only these are listed; the shipped store is the distribution's business.
const ANCHOR_PLACES: &[&str] = &[
	"/usr/local/share/ca-certificates",
	"/etc/pki/ca-trust/source/anchors",
	"/etc/ca-certificates/trust-source/anchors",
];

/// The proxy and certificate variables this layer reads, and no other part of the
/// environment.
const TLS_VARIABLES: &[&str] = &[
	"http_proxy",
	"https_proxy",
	"all_proxy",
	"no_proxy",
	"HTTP_PROXY",
	"HTTPS_PROXY",
	"ALL_PROXY",
	"NO_PROXY",
	"ssl_cert_file",
	"ssl_cert_dir",
	"SSL_CERT_FILE",
	"SSL_CERT_DIR",
	"curl_ca_bundle",
	"CURL_CA_BUNDLE",
	"git_ssl_cainfo",
	"GIT_SSL_CAINFO",
	"requests_ca_bundle",
	"REQUESTS_CA_BUNDLE",
	// The ones whose value turns verification off are read to be flagged, nothing else.
	"node_tls_reject_unauthorized",
	"NODE_TLS_REJECT_UNAUTHORIZED",
	"git_ssl_no_verify",
	"GIT_SSL_NO_VERIFY",
	"pythonhttpsverify",
	"PYTHONHTTPSVERIFY",
];

/// One `/etc/hosts` line, as it stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct HostLine {
	pub(super) address: String,
	pub(super) names: String,
	/// Whether it names this machine, and so is not a finding.
	pub(super) own: bool,
	pub(super) comment: bool,
}

/// `/etc/hosts` as lines of address and names. A line of another shape is left out.
pub(super) fn parse_hosts(text: &str, hostname: &str) -> Vec<HostLine> {
	text.lines()
		.filter_map(|line| {
			let trimmed = line.trim();
			if trimmed.is_empty() {
				return None;
			}
			let body = trimmed
				.split_once('#')
				.map_or(trimmed, |(before, _)| before.trim());
			if body.is_empty() {
				return Some(HostLine {
					address: String::new(),
					names: String::new(),
					own: false,
					comment: true,
				});
			}
			let mut fields = body.split_whitespace();
			let address = fields.next()?.to_string();
			let names: Vec<&str> = fields.collect();
			if names.is_empty() {
				return None;
			}
			let own = (address.starts_with("127.") || address == "::1" || address == "::")
				&& names.iter().any(|name| {
					*name == "localhost" || hostname == name.trim_end_matches('.')
				});
			Some(HostLine {
				address,
				names: names.join(" "),
				own,
				comment: false,
			})
		})
		.filter(|line| !line.comment)
		.collect()
}

/// This machine's own name, from `/etc/hostname`.
fn hostname() -> String {
	std::fs::read_to_string("/etc/hostname")
		.map(|text| text.trim().to_string())
		.unwrap_or_default()
}

/// The anchors added by hand, by path, size and time.
fn anchors(layer: &mut Layer) {
	let mut found = 0usize;
	for place in ANCHOR_PLACES {
		let Ok(entries) = std::fs::read_dir(Path::new(place)) else {
			continue;
		};
		for entry in entries.filter_map(Result::ok) {
			let Ok(meta) = entry.metadata() else {
				continue;
			};
			found += 1;
			layer.rows.push(format!(
				"certificate anchor {} · {} bytes · added {}",
				entry.path().display(),
				meta.len(),
				crate::loop_v1::tools::dates::stamp(super::common::mtime(&meta))
			));
		}
	}
	if found == 0 {
		layer
			.rows
			.push("no certificate anchor added by hand in the drop-in places".to_string());
	}
}

/// The proxy and certificate variables of this process, read only through the named list,
/// with any credentials cut out, and a verification-off value flagged.
pub(super) fn tls_variables() -> Vec<String> {
	let mut rows = Vec::new();
	for name in TLS_VARIABLES {
		let Some(value) = std::env::var(name).ok().filter(|value| !value.is_empty()) else {
			continue;
		};
		let lowered = name.to_ascii_lowercase();
		let turns_verification_off = match lowered.as_str() {
			"node_tls_reject_unauthorized" => value == "0",
			"git_ssl_no_verify" => value != "false" && value != "0",
			"pythonhttpsverify" => value == "0",
			_ => false,
		};
		if turns_verification_off {
			rows.push(format!(
				"! variable {name} turns TLS verification off; every key this harness sends \
				 rides that path"
			));
		} else if lowered.contains("proxy") && lowered != "no_proxy" {
			rows.push(format!(
				"variable {name} is set to {}; what leaves this machine rides it",
				cut_credentials(&value)
			));
		} else {
			rows.push(format!(
				"variable {name} is set to {}",
				cut_credentials(&value)
			));
		}
	}
	rows
}

/// The layer's rows: the anchors, the hosts lines that are not this machine, the nameservers,
/// and the variables.
pub(super) async fn read() -> Layer {
	let mut layer = Layer::new("trust");
	anchors(&mut layer);
	let own = hostname();
	match std::fs::read_to_string("/etc/hosts") {
		Ok(text) => {
			let mut others: Vec<String> = parse_hosts(&text, &own)
				.into_iter()
				.filter(|line| !line.own)
				.map(|line| format!("hosts {} names {}", line.address, line.names))
				.collect();
			if others.is_empty() {
				layer
					.rows
					.push("/etc/hosts holds nothing but this machine".to_string());
			} else {
				layer.rows.append(&mut others);
			}
		}
		Err(_) => layer.gaps.push("/etc/hosts was not readable".to_string()),
	}
	match std::fs::read_to_string("/etc/resolv.conf") {
		Ok(text) => layer.rows.push(format!(
			"nameservers as /etc/resolv.conf says: {}",
			text.trim()
		)),
		Err(_) => layer
			.gaps
			.push("/etc/resolv.conf was not readable".to_string()),
	}
	layer.rows.append(&mut tls_variables());
	layer.said = "the trust anchors added by hand, /etc/hosts, the nameservers, and the \
	              proxy and certificate variables"
		.to_string();
	layer.capped(super::common::TABLE_ROWS);
	layer
}

#[cfg(test)]
mod tests {
	use super::*;

	const HOSTS: &str = "# Static table lookup for host names.\n\
		127.0.0.1        localhost\n\
		::1              localhost\n\
		127.0.1.1        bench.internal bench\n\
		203.0.113.9      updates.example cdn.example\n";

	#[test]
	fn the_hosts_lines_that_are_not_this_machine_are_the_findings() {
		let lines = parse_hosts(HOSTS, "bench");
		let others: Vec<&HostLine> = lines.iter().filter(|line| !line.own).collect();
		assert_eq!(others.len(), 1, "{lines:?}");
		assert_eq!(others[0].address, "203.0.113.9");
		assert_eq!(others[0].names, "updates.example cdn.example");
		let own: Vec<&HostLine> = lines.iter().filter(|line| line.own).collect();
		assert_eq!(
			own.len(),
			3,
			"the loopback names and the machine's own are its: {lines:?}"
		);
	}

	#[test]
	fn a_hosts_file_that_only_names_itself_has_no_finding() {
		let lines = parse_hosts("127.0.0.1 localhost\n::1 localhost\n", "bench");
		assert!(lines.iter().all(|line| line.own));
	}
}
