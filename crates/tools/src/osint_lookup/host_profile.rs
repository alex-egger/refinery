//! `host_profile`: what is published about an IP address, from RIPEstat and Shodan's InternetDB,
//! the scanners' record and the network's registration.

use refinery_base::tool_impl;
use std::net::IpAddr;

use futures::future;
use rig::tool::ToolExecutionError;
use serde::Deserialize;
use serde_json::json;

use super::{Endpoints, rdap::joined, under};
use crate::{http, osint::cut};
use refinery_memory::now;

#[derive(Debug, Clone, Deserialize)]
pub struct HostProfileArgs {
	pub ip: String,
}

pub struct HostProfile;

tool_impl! {
	HostProfile {
		name: "host_profile",
		args: HostProfileArgs,
		description: "What is published about an IP address: the network it is in and who announces it (RIPEstat), and the ports, host names, vulnerabilities and tags Shodan's scanners have heard of it (InternetDB). It reads what scanners recorded; it does not scan the host.",
		parameters: json!({"type":"object","required":["ip"],"properties":{
					"ip":{"type":"string","description":"An IPv4 or IPv6 address"}
				}}),
		call: args => host_profile_in(&args, &Endpoints::live()).await,
	}
}

/// What the scanners have heard of an address.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Scan {
	#[serde(default)]
	pub(super) hostnames: Vec<String>,
	#[serde(default)]
	pub(super) ports: Vec<u16>,
	#[serde(default)]
	pub(super) vulns: Vec<String>,
	#[serde(default)]
	pub(super) cpes: Vec<String>,
	#[serde(default)]
	pub(super) tags: Vec<String>,
}

impl Scan {
	/// What it holds, as one line that says nothing of what is not there.
	pub fn said(&self) -> String {
		let ports: Vec<String> = self.ports.iter().map(u16::to_string).collect();
		let named = |list: &[String], none: &str| {
			if list.is_empty() {
				none.to_string()
			} else {
				list.join(", ")
			}
		};
		format!(
			"ports {} · host names {} · vulnerabilities named: {} · tags {}",
			named(&ports, "none on record"),
			named(&self.hostnames, "none"),
			named(&self.vulns, "none"),
			named(&self.tags, "none")
		)
	}
}

/// Shodan InternetDB's record of an address. `Ok(None)` when its scans have heard nothing of it.
pub async fn internetdb(
	ip: &IpAddr,
	endpoints: &Endpoints,
) -> Result<Option<Scan>, ToolExecutionError> {
	let url = under(&endpoints.internetdb, &format!("/{ip}"))?;
	let answer = http::get(&url, "application/json", &[]).await?;
	if answer.status == 404 {
		return Ok(None);
	}
	if !answer.ok() {
		return Err(http::refused(&answer));
	}
	let scan = http::json(&answer).and_then(|value| {
		serde_json::from_value::<Scan>(value).map_err(|error| {
			ToolExecutionError::other(format!("the answer is not InternetDB's shape: {error}"))
		})
	});
	Ok(Some(scan?))
}

/// The network an address is in, as RIPEstat announces it.
#[derive(Debug, Clone, Default, Deserialize)]
pub(super) struct Network {
	#[serde(default)]
	resource: String,
	#[serde(default)]
	announced: Option<bool>,
	#[serde(default)]
	asns: Vec<Asn>,
	#[serde(default)]
	block: Option<Block>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub(super) struct Asn {
	asn: u64,
	#[serde(default)]
	holder: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
struct Block {
	#[serde(default)]
	resource: String,
	#[serde(default)]
	desc: String,
}

pub(super) async fn network(
	ip: &IpAddr,
	endpoints: &Endpoints,
) -> Result<Network, ToolExecutionError> {
	let mut url = under(&endpoints.ripestat, "")?;
	url.query_pairs_mut()
		.append_pair("resource", &ip.to_string());
	let answer = http::get(&url, "application/json", &[]).await?;
	if !answer.ok() {
		return Err(http::refused(&answer));
	}
	let value = http::json(&answer)?;
	serde_json::from_value::<Network>(value["data"].clone()).map_err(|error| {
		ToolExecutionError::other(format!("the answer is not RIPEstat's shape: {error}"))
	})
}

/// The network as two lines: what it is, and who announces it.
fn network_lines(network: &Network) -> String {
	let mut out = String::new();
	let mut said = vec![network.resource.clone()];
	if let Some(announced) = network.announced {
		said.push(format!(
			"announced: {}",
			if announced { "yes" } else { "no" }
		));
	}
	if let Some(block) = &network.block
		&& !block.resource.is_empty()
	{
		// The registry's description is a paragraph; its first clause says what the block is.
		let first = block.desc.split(';').next().unwrap_or("").trim();
		// `Documentation (TEST-NET-3) (according to [RFC 5737]): what it is comes before the aside.`
		let described = first
			.split_once(") (")
			.map_or(first.to_string(), |(head, _)| format!("{head})"));
		said.push(format!(
			"block {}{}",
			block.resource,
			if described.is_empty() {
				String::new()
			} else {
				format!(", {described}")
			}
		));
	}
	out.push_str(&format!("network: {}\n", said.join(" · ")));
	if network.asns.is_empty() {
		if network.announced == Some(false) {
			out.push_str("origin: none, the address is not announced\n");
		}
	} else {
		let origins: Vec<String> = network
			.asns
			.iter()
			.map(|asn| {
				format!(
					"AS{}{}",
					asn.asn,
					if asn.holder.is_empty() {
						String::new()
					} else {
						format!(" {}", cut(&asn.holder, 80))
					}
				)
			})
			.collect();
		out.push_str(&format!("origin: {}\n", origins.join("; ")));
	}
	out
}

pub async fn host_profile_in(
	args: &HostProfileArgs,
	endpoints: &Endpoints,
) -> Result<String, ToolExecutionError> {
	let ip: IpAddr = args
		.ip
		.trim()
		.parse()
		.map_err(|_| ToolExecutionError::other("ip must be an IPv4 or IPv6 address"))?;
	let (scan, network) =
		future::join(internetdb(&ip, endpoints), network(&ip, endpoints)).await;
	// When neither answered, the call fails with both reasons; one that answered still speaks.
	let (scan, network) = match (scan, network) {
		(Err(scan), Err(network)) => {
			return Err(ToolExecutionError::other(format!(
				"neither source answered: {scan}; {network}"
			)));
		}
		(scan, network) => (scan, network),
	};
	let mut out = format!(
		"host_profile: {ip} · Shodan InternetDB and RIPEstat · asked {} · what scanners heard, not a scan of this run\n",
		now()
	);
	match network {
		Ok(network) => out.push_str(&network_lines(&network)),
		Err(said) => out.push_str(&format!("network: RIPEstat did not answer: {said}\n")),
	}
	match scan {
		Ok(Some(scan)) => {
			let ports: Vec<String> = scan.ports.iter().map(u16::to_string).collect();
			joined(&mut out, "ports", &ports);
			joined(&mut out, "host names", &scan.hostnames);
			if scan.vulns.is_empty() {
				out.push_str("vulnerabilities: none named\n");
			} else {
				joined(&mut out, "vulnerabilities", &scan.vulns);
			}
			joined(&mut out, "cpe", &scan.cpes);
			joined(&mut out, "tags", &scan.tags);
		}
		Ok(None) => out.push_str(
			"ports: none on record, and no vulnerabilities named: the scans have not heard this address\n",
		),
		Err(said) => out.push_str(&format!(
			"scan: Shodan InternetDB did not answer: {said}\n"
		)),
	}
	out.push_str(&format!(
		"urls: {}/{ip} · {}?resource={ip}\n",
		endpoints.internetdb.trim_end_matches('/'),
		endpoints.ripestat
	));
	Ok(out)
}

#[cfg(test)]
mod tests;
