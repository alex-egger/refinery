//! `dns_lookup`: the records a name publishes, as a resolver answers them.

use std::{net::IpAddr, time::Duration};

use hickory_resolver::{
	TokioResolver,
	config::{NameServerConfig, ResolverConfig},
	net::{NetError, runtime::TokioRuntimeProvider},
	proto::rr::{RData, RecordType},
};

use rig::tool::{Tool, ToolContext, ToolExecutionError};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{cut, validate_domain};

const DNS_TIMEOUT: Duration = Duration::from_secs(5);

const MAX_RECORDS: usize = 20;

// ---------------------------------------------------------------------------------------
// dns_lookup
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
pub struct DnsLookupArgs {
	/// A domain such as `example.com`, or an IP for a PTR lookup.
	pub name: String,
	/// `A`, `AAAA`, `MX`, `TXT`, `NS`, `SOA`, `CAA`, `SRV`, `PTR`, or `summary` (the default:
	/// A, AAAA, MX, NS, TXT and SOA in one call).
	#[serde(default)]
	pub record_type: Option<String>,
	/// A resolver to ask instead of the system's, by IP.
	#[serde(default)]
	pub resolver: Option<String>,
}

pub struct DnsLookup;

impl Tool for DnsLookup {
	const NAME: &'static str = "dns_lookup";
	type Error = ToolExecutionError;
	type Args = DnsLookupArgs;
	type Output = String;

	fn description(&self) -> String {
		"Look up DNS records for a domain (A, AAAA, MX, TXT, NS, SOA, CAA, SRV) or the name behind an IP (PTR)."
			.to_string()
	}

	fn parameters(&self) -> Value {
		json!({"type":"object","required":["name"],"properties":{
			"name":{"type":"string","description":"Domain such as example.com; an IP address when record_type is PTR"},
			"record_type":{"type":"string","enum":["summary","A","AAAA","MX","TXT","NS","SOA","CAA","SRV","PTR"],"description":"Default summary: A, AAAA, MX, NS, TXT and SOA"},
			"resolver":{"type":"string","description":"Optional resolver IP instead of the system's"}
		}})
	}

	async fn call(
		&self,
		_ctx: &mut ToolContext,
		args: Self::Args,
	) -> Result<String, Self::Error> {
		dns_lookup_exec(args).await
	}
}

enum Lookup {
	Summary,
	Single(RecordType),
}

fn lookup_kind(raw: Option<&str>) -> Result<Lookup, ToolExecutionError> {
	Ok(
		match raw
			.map(str::trim)
			.unwrap_or("summary")
			.to_ascii_uppercase()
			.as_str()
		{
			"" | "SUMMARY" => Lookup::Summary,
			"A" => Lookup::Single(RecordType::A),
			"AAAA" => Lookup::Single(RecordType::AAAA),
			"MX" => Lookup::Single(RecordType::MX),
			"TXT" => Lookup::Single(RecordType::TXT),
			"NS" => Lookup::Single(RecordType::NS),
			"SOA" => Lookup::Single(RecordType::SOA),
			"CAA" => Lookup::Single(RecordType::CAA),
			"SRV" => Lookup::Single(RecordType::SRV),
			"PTR" => Lookup::Single(RecordType::PTR),
			_ => {
				return Err(ToolExecutionError::other(
					"record_type must be summary, A, AAAA, MX, TXT, NS, SOA, CAA, SRV or PTR",
				));
			}
		},
	)
}

/// The reverse name of an IP: `8.8.8.8` becomes `8.8.8.8.in-addr.arpa.`.
fn reverse_name(ip: IpAddr) -> String {
	match ip {
		IpAddr::V4(v4) => {
			let [a, b, c, d] = v4.octets();
			format!("{d}.{c}.{b}.{a}.in-addr.arpa.")
		}
		IpAddr::V6(v6) => {
			let mut nibbles: Vec<String> = v6
				.octets()
				.iter()
				.flat_map(|byte| [byte >> 4, byte & 0xf])
				.map(|nibble| format!("{nibble:x}"))
				.collect();
			nibbles.reverse();
			format!("{}.ip6.arpa.", nibbles.join("."))
		}
	}
}

fn resolver(resolver_ip: Option<&str>) -> Result<TokioResolver, ToolExecutionError> {
	let mut builder = match resolver_ip.map(str::trim).filter(|s| !s.is_empty()) {
		Some(raw) => {
			let ip: IpAddr = raw
				.parse()
				.map_err(|_| ToolExecutionError::other("resolver must be an IP address"))?;
			TokioResolver::builder_with_config(
				ResolverConfig::from_name_servers(vec![NameServerConfig::udp_and_tcp(ip)]),
				TokioRuntimeProvider::default(),
			)
		}
		None => TokioResolver::builder_tokio()
			.map_err(|e| ToolExecutionError::other(format!("no system resolver: {e}")))?,
	};
	let options = builder.options_mut();
	options.timeout = DNS_TIMEOUT;
	options.attempts = 2;
	builder
		.build()
		.map_err(|e| ToolExecutionError::other(format!("resolver setup failed: {e}")))
}

/// One record's data as a person reads it. A type this tool does not shape gives `None`.
fn format_rdata(data: &RData) -> Option<String> {
	Some(match data {
		RData::A(a) => a.0.to_string(),
		RData::AAAA(a) => a.0.to_string(),
		RData::CNAME(n) => n.0.to_string(),
		RData::NS(n) => n.0.to_string(),
		RData::PTR(n) => n.0.to_string(),
		RData::MX(mx) => format!("{} {}", mx.preference, mx.exchange),
		RData::TXT(txt) => txt
			.txt_data
			.iter()
			.map(|part| format!("\"{}\"", cut(&String::from_utf8_lossy(part), 200)))
			.collect::<Vec<_>>()
			.join(" "),
		RData::SOA(soa) => format!(
			"{} {} serial={} refresh={} retry={} expire={} minimum={}",
			soa.mname, soa.rname, soa.serial, soa.refresh, soa.retry, soa.expire, soa.minimum
		),
		RData::CAA(caa) => format!(
			"{} {} \"{}\"",
			if caa.issuer_critical { 128 } else { 0 },
			caa.tag,
			String::from_utf8_lossy(&caa.value)
		),
		RData::SRV(srv) => format!(
			"{} {} {} {}",
			srv.priority, srv.weight, srv.port, srv.target
		),
		_ => return None,
	})
}

/// Why a lookup came back empty, in a sentence.
fn explain(error: &NetError) -> String {
	if error.is_nx_domain() {
		"the name does not exist (NXDOMAIN)".to_string()
	} else if error.is_no_records_found() {
		"no record of this type".to_string()
	} else if matches!(error, NetError::Timeout) {
		"the resolver did not answer in time".to_string()
	} else {
		cut(&error.to_string(), 200)
	}
}

/// The answers of one type, with the names they point on to when the server sent those too.
async fn query(
	resolver: &TokioResolver,
	name: &str,
	record_type: RecordType,
) -> Result<Vec<String>, String> {
	let lookup = resolver
		.lookup(name.to_string(), record_type)
		.await
		.map_err(|e| explain(&e))?;
	let answers = lookup.answers();
	let mut lines = Vec::new();
	for record in answers {
		if record.record_type() != record_type && record.record_type() != RecordType::CNAME {
			continue;
		}
		if lines.len() == MAX_RECORDS {
			lines.push(format!(
				"[... {} more record(s)]",
				answers.len() - MAX_RECORDS
			));
			break;
		}
		if let Some(text) = format_rdata(&record.data) {
			lines.push(format!(
				"{:<5} {:<48} ttl={:<7} {}",
				format!("{:?}", record.record_type()),
				cut(&record.name.to_string(), 48),
				record.ttl,
				text
			));
		}
	}
	Ok(lines)
}

pub(super) async fn dns_lookup_exec(
	args: DnsLookupArgs,
) -> Result<String, ToolExecutionError> {
	let (name, types) = match lookup_kind(args.record_type.as_deref())? {
		Lookup::Single(RecordType::PTR) => {
			let ip: IpAddr = args
				.name
				.trim()
				.parse()
				.map_err(|_| ToolExecutionError::other("PTR needs an IP address"))?;
			(reverse_name(ip), vec![RecordType::PTR])
		}
		Lookup::Single(kind) => {
			if args.name.trim().parse::<IpAddr>().is_ok() {
				return Err(ToolExecutionError::other(
					"an IP address is only a name to look up with record_type PTR",
				));
			}
			(validate_domain(&args.name)?, vec![kind])
		}
		Lookup::Summary => (
			validate_domain(&args.name)?,
			vec![
				RecordType::A,
				RecordType::AAAA,
				RecordType::MX,
				RecordType::NS,
				RecordType::TXT,
				RecordType::SOA,
			],
		),
	};
	let resolver = resolver(args.resolver.as_deref())?;
	let queries: Vec<_> = types
		.iter()
		.map(|kind| query(&resolver, &name, *kind))
		.collect();
	let outcomes = futures::future::join_all(queries).await;

	let mut out = format!(
		"dns_lookup: name={name} resolver={}\n",
		args.resolver
			.as_deref()
			.map(str::trim)
			.filter(|s| !s.is_empty())
			.unwrap_or("system")
	);
	for (kind, outcome) in types.iter().zip(outcomes) {
		match outcome {
			Ok(lines) if lines.is_empty() => {
				out.push_str(&format!(
					"{:<5} (no record of this type)\n",
					format!("{kind:?}")
				));
			}
			Ok(lines) => {
				for line in lines {
					out.push_str(&line);
					out.push('\n');
				}
			}
			Err(reason) => out.push_str(&format!("{:<5} ({reason})\n", format!("{kind:?}"))),
		}
	}
	Ok(out)
}

#[cfg(test)]
mod tests {
	use super::super::tls::tls_host;
	use super::*;
	use hickory_resolver::proto::rr::{
		Name,
		rdata::{A, AAAA, CNAME, NS, PTR},
	};
	use std::net::{Ipv4Addr, Ipv6Addr};

	#[test]
	fn names_are_validated_and_reversed() {
		assert_eq!(validate_domain(" example.com. ").unwrap(), "example.com.");
		assert_eq!(
			validate_domain("_sip._tcp.example.com").unwrap(),
			"_sip._tcp.example.com."
		);
		for bad in [
			"",
			"a..b",
			"exa mple.com",
			"example.com/path",
			"https://example.com",
		] {
			assert!(validate_domain(bad).is_err(), "{bad}");
		}
		assert_eq!(
			reverse_name("8.8.8.8".parse().unwrap()),
			"8.8.8.8.in-addr.arpa."
		);
		assert_eq!(
			reverse_name("2001:db8::1".parse().unwrap()),
			"1.0.".to_string() + &"0.".repeat(22) + "8.b.d.0.1.0.0.2.ip6.arpa.",
		);
		assert_eq!(tls_host("https://example.com/").unwrap().0, "example.com");
		assert!(tls_host("example.com:8443").is_err());
		assert!(tls_host("exa mple.com").is_err());
		assert_eq!(
			tls_host("127.0.0.1").unwrap().1,
			Some("127.0.0.1".parse().unwrap())
		);
		assert!(matches!(lookup_kind(None), Ok(Lookup::Summary)));
		assert!(matches!(
			lookup_kind(Some(" mx ")),
			Ok(Lookup::Single(RecordType::MX))
		));
		assert!(lookup_kind(Some("AXFR")).is_err());
	}

	#[test]
	fn records_are_shaped_for_reading() {
		let name = |s: &str| s.parse::<Name>().unwrap();
		assert_eq!(
			format_rdata(&RData::A(A(Ipv4Addr::new(1, 2, 3, 4)))).unwrap(),
			"1.2.3.4"
		);
		assert_eq!(
			format_rdata(&RData::AAAA(AAAA(Ipv6Addr::new(
				0x2606, 0x2800, 0, 0, 0, 0, 0, 1
			))))
			.unwrap(),
			"2606:2800::1"
		);
		assert_eq!(
			format_rdata(&RData::NS(NS(name("a.iana-servers.net.")))).unwrap(),
			"a.iana-servers.net."
		);
		assert_eq!(
			format_rdata(&RData::CNAME(CNAME(name("www.example.com.")))).unwrap(),
			"www.example.com."
		);
		assert_eq!(
			format_rdata(&RData::PTR(PTR(name("dns.google.")))).unwrap(),
			"dns.google."
		);
	}
}
