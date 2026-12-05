//! `dns_lookup`, `tls_cert` and `http_headers`: what a name publishes about itself.
//!
//! The two tools that connect, `tls_cert` and `http_headers`, only reach the public internet:
//! a name that resolves to a loopback, private, link-local or reserved address is refused.

use std::{
	collections::HashMap,
	net::{IpAddr, SocketAddr},
	sync::{Arc, Mutex},
	time::{Duration, SystemTime, UNIX_EPOCH},
};

use hickory_resolver::{
	TokioResolver,
	config::{NameServerConfig, ResolverConfig},
	net::{NetError, runtime::TokioRuntimeProvider},
	proto::rr::{RData, RecordType},
};
use rig::tool::{Tool, ToolContext, ToolExecutionError};
use rustls::{
	DigitallySignedStruct, ProtocolVersion, SignatureScheme,
	client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
	pki_types::{CertificateDer, ServerName, UnixTime},
};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::net::{TcpStream, lookup_host};
use tokio_rustls::TlsConnector;
use url::{Host, Url};
use x509_parser::{
	objects::{oid_registry, oid2sn},
	prelude::*,
};

use super::{http, web};

const RESOLVE_TIMEOUT: Duration = Duration::from_secs(5);
const DNS_TIMEOUT: Duration = Duration::from_secs(5);
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_HOPS: usize = 10;
const DEFAULT_HOPS: usize = 8;
const HEADERS_PER_HOP: usize = 40;
const HEADER_VALUE_CHARS: usize = 240;
const DEFAULT_MAX_CHARS: usize = 12_000;
const MAX_CHARS: usize = 40_000;
const MAX_RECORDS: usize = 20;
/// Shown as a count only: these carry sessions and credentials.
const REDACTED: [&str; 4] = [
	"set-cookie",
	"cookie",
	"authorization",
	"proxy-authorization",
];

pub(super) fn cut(text: &str, max_chars: usize) -> String {
	if text.chars().count() <= max_chars {
		text.to_string()
	} else {
		let mut cut: String = text.chars().take(max_chars).collect();
		cut.push('…');
		cut
	}
}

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

/// A domain as a fully qualified name, with the final dot.
pub(super) fn validate_domain(raw: &str) -> Result<String, ToolExecutionError> {
	let name = raw.trim().trim_end_matches('.');
	if name.is_empty()
		|| name.len() > 253
		|| !name
			.chars()
			.all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
		|| name
			.split('.')
			.any(|label| label.is_empty() || label.len() > 63)
	{
		return Err(ToolExecutionError::other(format!(
			"'{raw}' is not a domain name"
		)));
	}
	Ok(format!("{name}."))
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

// ---------------------------------------------------------------------------------------
// tls_cert
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
pub struct TlsCertArgs {
	/// Hostname, without a scheme or a path. An IP reads the certificate served there.
	pub host: String,
	#[serde(default)]
	pub port: Option<u16>,
}

pub struct TlsCert;

impl Tool for TlsCert {
	const NAME: &'static str = "tls_cert";
	type Error = ToolExecutionError;
	type Args = TlsCertArgs;
	type Output = String;

	fn description(&self) -> String {
		"Read the certificate a host presents over TLS: subject, issuer, validity and days left, alternative names, key and signature algorithm, and the chain. The chain is not verified, so expired and self-signed certificates can be read."
			.to_string()
	}

	fn parameters(&self) -> Value {
		json!({"type":"object","required":["host"],"properties":{
			"host":{"type":"string","description":"Hostname without a scheme, such as example.com"},
			"port":{"type":"integer","description":"Default 443"}
		}})
	}

	async fn call(
		&self,
		_ctx: &mut ToolContext,
		args: Self::Args,
	) -> Result<String, Self::Error> {
		tls_cert_exec(args).await
	}
}

/// Accepts every chain and every handshake signature. The point is to read what the server
/// presents, not to trust it; nothing is sent over this connection but the handshake.
#[derive(Debug)]
struct ReadAnything;

impl ServerCertVerifier for ReadAnything {
	fn verify_server_cert(
		&self,
		_end_entity: &CertificateDer<'_>,
		_intermediates: &[CertificateDer<'_>],
		_server_name: &ServerName<'_>,
		_ocsp_response: &[u8],
		_now: UnixTime,
	) -> Result<ServerCertVerified, rustls::Error> {
		Ok(ServerCertVerified::assertion())
	}

	fn verify_tls12_signature(
		&self,
		_message: &[u8],
		_cert: &CertificateDer<'_>,
		_dss: &DigitallySignedStruct,
	) -> Result<HandshakeSignatureValid, rustls::Error> {
		Ok(HandshakeSignatureValid::assertion())
	}

	fn verify_tls13_signature(
		&self,
		_message: &[u8],
		_cert: &CertificateDer<'_>,
		_dss: &DigitallySignedStruct,
	) -> Result<HandshakeSignatureValid, rustls::Error> {
		Ok(HandshakeSignatureValid::assertion())
	}

	fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
		rustls::crypto::ring::default_provider()
			.signature_verification_algorithms
			.supported_schemes()
	}
}

fn tls_host(raw: &str) -> Result<(String, Option<IpAddr>), ToolExecutionError> {
	let host = raw.trim().trim_end_matches('/');
	let host = host.strip_prefix("https://").unwrap_or(host);
	let host = host.strip_prefix("http://").unwrap_or(host);
	if host.is_empty()
		|| host.contains('/')
		|| host.contains('?')
		|| host.contains(':')
		|| !host
			.chars()
			.all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
	{
		return Err(ToolExecutionError::other(
			"host must be a hostname without a scheme, path or port, such as example.com",
		));
	}
	Ok((host.to_string(), host.parse::<IpAddr>().ok()))
}

/// A Unix timestamp as `YYYY-MM-DD`.
fn date(unix: i64) -> String {
	let (year, month, day) = civil_from_days(unix.div_euclid(86_400));
	format!("{year:04}-{month:02}-{day:02}")
}

/// Days since 1970-01-01 as a civil date (Howard Hinnant's algorithm). The memory file's
/// timestamps are made from it too.
pub(crate) fn civil_from_days(days: i64) -> (i64, u32, u32) {
	let z = days + 719_468;
	let era = z.div_euclid(146_097);
	let doe = z.rem_euclid(146_097);
	let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
	let year = yoe + era * 400;
	let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
	let mp = (5 * doy + 2) / 153;
	let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
	let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
	(if month <= 2 { year + 1 } else { year }, month, day)
}

fn now_unix() -> i64 {
	SystemTime::now()
		.duration_since(UNIX_EPOCH)
		.map(|d| d.as_secs() as i64)
		.unwrap_or(0)
}

/// The algorithm names a person reads, by OID; the registry's name or the OID itself otherwise.
const ALGORITHM_NAMES: &[(&str, &str)] = &[
	("1.2.840.113549.1.1.1", "RSA"),
	("1.2.840.113549.1.1.10", "RSA-PSS"),
	("1.2.840.10045.2.1", "EC"),
	("1.3.101.110", "X25519"),
	("1.3.101.111", "X448"),
	("1.3.101.112", "Ed25519"),
	("1.3.101.113", "Ed448"),
	("1.2.840.10045.3.1.7", "P-256"),
	("1.3.132.0.34", "P-384"),
	("1.3.132.0.35", "P-521"),
	("1.3.132.0.10", "secp256k1"),
	("1.2.840.113549.1.1.4", "SHA1withRSA"),
	("1.2.840.113549.1.1.5", "SHA1withRSA"),
	("1.2.840.113549.1.1.11", "SHA256withRSA"),
	("1.2.840.113549.1.1.12", "SHA384withRSA"),
	("1.2.840.113549.1.1.13", "SHA512withRSA"),
	("1.2.840.113549.1.1.14", "SHA224withRSA"),
	("1.2.840.10045.4.1", "SHA1withECDSA"),
	("1.2.840.10045.4.3.1", "SHA224withECDSA"),
	("1.2.840.10045.4.3.2", "SHA256withECDSA"),
	("1.2.840.10045.4.3.3", "SHA384withECDSA"),
	("1.2.840.10045.4.3.4", "SHA512withECDSA"),
	("2.16.840.1.101.3.4.3.17", "ML-DSA-44"),
	("2.16.840.1.101.3.4.3.18", "ML-DSA-65"),
	("2.16.840.1.101.3.4.3.19", "ML-DSA-87"),
];

fn algorithm(oid: &asn1_rs::Oid<'_>) -> String {
	let dotted = oid.to_string();
	ALGORITHM_NAMES
		.iter()
		.find(|(known, _)| *known == dotted)
		.map(|(_, name)| (*name).to_string())
		.or_else(|| oid2sn(oid, oid_registry()).ok().map(str::to_string))
		.unwrap_or(dotted)
}

fn parse_certificate<'der, 'bytes>(
	der: &'der CertificateDer<'bytes>,
) -> Result<X509Certificate<'der>, ToolExecutionError> {
	x509_parser::parse_x509_certificate(der.as_ref())
		.map(|(_, certificate)| certificate)
		.map_err(|e| {
			ToolExecutionError::other(format!(
				"could not parse a certificate: {}",
				cut(&format!("{e}"), 160)
			))
		})
}

fn ip_from_bytes(bytes: &[u8]) -> Option<IpAddr> {
	match bytes.len() {
		4 => Some(IpAddr::V4(std::net::Ipv4Addr::from(
			<[u8; 4]>::try_from(bytes).ok()?,
		))),
		16 => Some(IpAddr::V6(std::net::Ipv6Addr::from(
			<[u8; 16]>::try_from(bytes).ok()?,
		))),
		_ => None,
	}
}

fn leaf_lines(cert: &X509Certificate<'_>) -> String {
	let tbs = &cert.tbs_certificate;
	let not_before = tbs.validity.not_before.timestamp();
	let not_after = tbs.validity.not_after.timestamp();
	let now = now_unix();
	let validity = if now < not_before {
		format!(
			"{} → {} (not valid yet; starts in {} day(s))",
			date(not_before),
			date(not_after),
			(not_before - now + 86_399) / 86_400
		)
	} else if now > not_after {
		format!(
			"{} → {} (expired {} day(s) ago)",
			date(not_before),
			date(not_after),
			(now - not_after).div_euclid(86_400)
		)
	} else {
		format!(
			"{} → {} ({} day(s) left)",
			date(not_before),
			date(not_after),
			(not_after - now).div_euclid(86_400)
		)
	};
	let names: Vec<String> = cert
		.subject_alternative_name()
		.ok()
		.flatten()
		.map(|extension| {
			extension
				.value
				.general_names
				.iter()
				.filter_map(|name| match name {
					GeneralName::DNSName(dns) => Some(dns.to_string()),
					GeneralName::IPAddress(bytes) => Some(
						ip_from_bytes(bytes)
							.map(|ip| ip.to_string())
							.unwrap_or_else(|| format!("{bytes:02x?}")),
					),
					_ => None,
				})
				.collect()
		})
		.unwrap_or_default();
	let bits = tbs
		.subject_pki
		.parsed()
		.map(|key| key.key_size())
		.unwrap_or(0);
	let curve = tbs
		.subject_pki
		.algorithm
		.parameters
		.as_ref()
		.and_then(|any| any.as_oid().ok())
		.map(|oid| algorithm(&oid));
	let key_algorithm = algorithm(&tbs.subject_pki.algorithm.algorithm);
	let key = [
		Some(key_algorithm),
		curve,
		(bits > 0).then(|| format!("{bits} bit")),
	]
	.into_iter()
	.flatten()
	.collect::<Vec<_>>()
	.join(", ");
	let self_signed = cert.subject().as_raw() == cert.issuer().as_raw();
	format!(
		"subject: {}\nissuer: {}\nserial: {}\nvalid: {validity}\nalternative names: {}\nkey: {key}\nsignature: {}\nself-signed: {}",
		cert.subject(),
		cert.issuer(),
		cert.raw_serial_as_string(),
		if names.is_empty() {
			"(none)".to_string()
		} else {
			names.join(", ")
		},
		algorithm(&cert.signature_algorithm.algorithm),
		if self_signed { "yes" } else { "no" },
	)
}

async fn handshake(
	host: &str,
	ip: Option<IpAddr>,
	port: u16,
) -> Result<(Vec<CertificateDer<'static>>, Option<&'static str>), ToolExecutionError> {
	let addresses = resolve_public(host, port).await?;
	crate::install_tls_provider();
	let config = rustls::ClientConfig::builder()
		.dangerous()
		.with_custom_certificate_verifier(Arc::new(ReadAnything))
		.with_no_client_auth();
	let connector = TlsConnector::from(Arc::new(config));
	let server_name = match ip {
		Some(ip) => ServerName::IpAddress(rustls::pki_types::IpAddr::from(ip)),
		None => ServerName::try_from(host.to_string()).map_err(|_| {
			ToolExecutionError::other(format!("'{host}' is not a name TLS can ask for"))
		})?,
	};
	let stream = tokio::time::timeout(HANDSHAKE_TIMEOUT, async {
		let tcp = TcpStream::connect(&addresses[..]).await?;
		connector.connect(server_name, tcp).await
	})
	.await
	.map_err(|_| {
		ToolExecutionError::other(format!(
			"'{host}:{port}' did not complete a TLS handshake in 15 seconds"
		))
	})?
	.map_err(|e| {
		ToolExecutionError::other(format!("TLS handshake with '{host}:{port}' failed: {e}"))
	})?;
	let (_, connection) = stream.get_ref();
	let certificates = connection
		.peer_certificates()
		.map(<[CertificateDer<'static>]>::to_vec)
		.unwrap_or_default();
	// The version as it is written: `TLS 1.3`.
	let version = connection.protocol_version().map(|version| match version {
		ProtocolVersion::TLSv1_3 => "TLS 1.3",
		ProtocolVersion::TLSv1_2 => "TLS 1.2",
		_ => "an older TLS",
	});
	Ok((certificates, version))
}

pub(super) async fn tls_cert_exec(args: TlsCertArgs) -> Result<String, ToolExecutionError> {
	let (host, ip) = tls_host(&args.host)?;
	let port = args.port.unwrap_or(443);
	if port == 0 {
		return Err(ToolExecutionError::other("port must be 1..=65535"));
	}
	let (chain, version) = handshake(&host, ip, port).await?;
	if chain.is_empty() {
		return Err(ToolExecutionError::other(format!(
			"'{host}:{port}' completed the handshake without presenting a certificate"
		)));
	}
	let mut out = format!(
		"tls_cert: host={host} port={port} chain={} tls={}\nchain verified: no (read as presented)\n\n[leaf]\n{}\n",
		chain.len(),
		version.unwrap_or("unknown"),
		leaf_lines(&parse_certificate(&chain[0])?)
	);
	if chain.len() > 1 {
		out.push_str("\n[chain]\n");
		for (index, der) in chain.iter().enumerate() {
			out.push_str(&format!(
				"{}. {}\n",
				index + 1,
				match parse_certificate(der) {
					Ok(cert) => format!(
						"{} ← {}, expires {}",
						cert.subject(),
						cert.issuer(),
						date(cert.tbs_certificate.validity.not_after.timestamp())
					),
					Err(_) => "(a certificate this tool could not parse)".to_string(),
				}
			));
		}
	}
	Ok(out)
}

// ---------------------------------------------------------------------------------------
// http_headers
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
pub struct HttpHeadersArgs {
	pub url: String,
	/// `head` (the default) sends a HEAD request; `get` sends GET. Either way the body is not read.
	#[serde(default)]
	pub method: Option<String>,
	/// How many redirects to follow. Default 8, at most 10.
	#[serde(default)]
	pub max_hops: Option<usize>,
	#[serde(default)]
	pub max_chars: Option<usize>,
}

pub struct HttpHeaders;

impl Tool for HttpHeaders {
	const NAME: &'static str = "http_headers";
	type Error = ToolExecutionError;
	type Args = HttpHeadersArgs;
	type Output = String;

	fn description(&self) -> String {
		"Show the status line and headers a URL answers with, for every hop of its redirect chain. The body is never read."
			.to_string()
	}

	fn parameters(&self) -> Value {
		json!({"type":"object","required":["url"],"properties":{
			"url":{"type":"string","description":"Absolute http/https URL"},
			"method":{"type":"string","enum":["head","get"],"description":"Default head; a server that refuses HEAD is asked again with GET"},
			"max_hops":{"type":"integer","description":"Redirects to follow (default 8, max 10)"},
			"max_chars":{"type":"integer","description":"Output cap (default 12000, max 40000)"}
		}})
	}

	async fn call(
		&self,
		_ctx: &mut ToolContext,
		args: Self::Args,
	) -> Result<String, Self::Error> {
		http_headers_exec(args).await
	}
}

/// Answers each name with the addresses that were just vetted for it, and nothing else, so
/// the connection cannot be sent somewhere the guard has not seen.
#[derive(Debug, Default)]
struct Pinned {
	addresses: Mutex<HashMap<String, Vec<SocketAddr>>>,
}

impl Pinned {
	fn vet(&self, host: &str, addresses: Vec<SocketAddr>) {
		self.addresses
			.lock()
			.unwrap_or_else(|error| error.into_inner())
			.insert(host.to_string(), addresses);
	}
}

impl reqwest::dns::Resolve for Pinned {
	fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
		let answer = self
			.addresses
			.lock()
			.unwrap_or_else(|error| error.into_inner())
			.get(name.as_str())
			.cloned();
		Box::pin(async move {
			match answer {
				Some(addresses) if !addresses.is_empty() => {
					Ok(Box::new(addresses.into_iter()) as reqwest::dns::Addrs)
				}
				_ => {
					Err(format!("{} was not resolved for this request", name.as_str()).into())
				}
			}
		})
	}
}

/// The public addresses of `host:port`. A name with any address that would reach this machine
/// or a network behind it is refused whole.
async fn resolve_public(host: &str, port: u16) -> Result<Vec<SocketAddr>, ToolExecutionError> {
	let resolved = tokio::time::timeout(RESOLVE_TIMEOUT, lookup_host((host, port)))
		.await
		.map_err(|_| {
			ToolExecutionError::other(format!("'{host}' did not resolve in 5 seconds"))
		})?
		.map_err(|e| ToolExecutionError::other(format!("'{host}' did not resolve: {e}")))?;
	let addresses: Vec<SocketAddr> = resolved.collect();
	if addresses.is_empty() {
		return Err(ToolExecutionError::other(format!(
			"'{host}' has no address"
		)));
	}
	if let Some(refused) = addresses.iter().find(|address| !is_public(address.ip())) {
		return Err(ToolExecutionError::other(format!(
			"refused: '{host}' resolves to {}, which is a loopback, private, link-local or reserved address; this tool only reaches the public internet",
			refused.ip()
		)));
	}
	Ok(addresses)
}

/// Whether an address can only be somewhere on the public internet.
pub(super) fn is_public(ip: IpAddr) -> bool {
	match ip.to_canonical() {
		IpAddr::V4(v4) => {
			let [a, b, _, _] = v4.octets();
			let shared = a == 100 && (64..=127).contains(&b);
			let benchmark = a == 198 && (18..=19).contains(&b);
			!(v4.is_loopback()
				|| v4.is_private()
				|| v4.is_link_local()
				|| v4.is_unspecified()
				|| v4.is_multicast()
				|| v4.is_broadcast()
				|| v4.is_documentation()
				|| a == 0
				|| shared
				|| benchmark)
		}
		IpAddr::V6(v6) => {
			// Site-local (fec0::/10) is deprecated, but still routed on some networks.
			let octets = v6.octets();
			let site_local = (octets[0] == 0xfe) && (octets[1] & 0xc0) == 0xc0;
			// 2001:db8::/32 and 3fff::/20 are for documentation.
			let documented = (octets[..4] == [0x20, 0x01, 0x0d, 0xb8])
				|| (octets[..2] == [0x3f, 0xff] && (octets[2] & 0xf0) == 0xf0);
			!(v6.is_loopback()
				|| v6.is_unspecified()
				|| v6.is_multicast()
				|| v6.is_unique_local()
				|| v6.is_unicast_link_local()
				|| documented
				|| site_local)
		}
	}
}

/// How many single-character insertions, deletions or changes turn `a` into `b`.
pub(super) fn edits(a: &str, b: &str) -> usize {
	let b: Vec<char> = b.chars().collect();
	let mut row: Vec<usize> = (0..=b.len()).collect();
	for (at, left) in a.chars().enumerate() {
		let mut next = vec![at + 1];
		for (at, right) in b.iter().enumerate() {
			next.push(
				(if left == *right { 0 } else { 1 } + row[at])
					.min(row[at + 1] + 1)
					.min(next[at] + 1),
			);
		}
		row = next;
	}
	row[b.len()]
}

/// The host a URL names, as `lookup_host` takes it (an IPv6 literal in brackets, so it is not
/// mistaken for a name), and its port.
fn host_and_port(url: &Url) -> Option<(String, u16)> {
	let port = url.port_or_known_default()?;
	Some(match url.host()? {
		Host::Domain(domain) => (domain.to_string(), port),
		Host::Ipv4(ip) => (ip.to_string(), port),
		Host::Ipv6(ip) => (format!("[{ip}]"), port),
	})
}

/// The headers of one hop, one per line, as they came.
fn headers_of(response: &reqwest::Response) -> Vec<String> {
	let headers = response.headers();
	let mut lines: Vec<String> = Vec::new();
	for name in headers.keys() {
		if lines.len() == HEADERS_PER_HOP {
			lines.push(format!(
				"[... {} more header(s)]",
				headers.len() - HEADERS_PER_HOP
			));
			break;
		}
		let name = name.as_str();
		let shown = if REDACTED.contains(&name) {
			format!(
				"[redacted, {} header(s)]",
				headers.get_all(name).iter().count()
			)
		} else {
			headers
				.get_all(name)
				.iter()
				.filter_map(|value| value.to_str().ok())
				.map(|value| cut(value.trim(), HEADER_VALUE_CHARS))
				.collect::<Vec<_>>()
				.join(", ")
		};
		lines.push(format!("{name}: {shown}"));
	}
	lines
}

pub(super) async fn http_headers_exec(
	args: HttpHeadersArgs,
) -> Result<String, ToolExecutionError> {
	let method = match args.method.as_deref().map(str::trim).unwrap_or("head") {
		"head" | "" => reqwest::Method::HEAD,
		"get" => reqwest::Method::GET,
		_ => return Err(ToolExecutionError::other("method must be `head` or `get`")),
	};
	let max_hops = args.max_hops.unwrap_or(DEFAULT_HOPS).clamp(1, MAX_HOPS);
	let max_chars = args
		.max_chars
		.unwrap_or(DEFAULT_MAX_CHARS)
		.clamp(1, MAX_CHARS);
	let pinned = Arc::new(Pinned::default());
	let client = http::builder()?
		.redirect(reqwest::redirect::Policy::none())
		.dns_resolver(Arc::clone(&pinned))
		.build()
		.map_err(|e| ToolExecutionError::other(format!("HTTP client setup failed: {e}")))?;

	let mut url = web::parse_http_url(&args.url)?;
	let requested = url.to_string();
	let mut out = String::new();
	let mut hops = 0usize;
	let mut unfollowed: Option<String> = None;
	while hops < max_hops {
		let (host, port) = host_and_port(&url)
			.ok_or_else(|| ToolExecutionError::other("URL must include a host"))?;
		let addresses = resolve_public(&host, port).await?;
		pinned.vet(&host, addresses);
		let mut response = send(&client, method.clone(), &url).await?;
		let mut note = "";
		// Quite a few servers answer a HEAD with 405 or 501; they mean GET.
		if method == reqwest::Method::HEAD && matches!(response.status().as_u16(), 405 | 501) {
			response = send(&client, reqwest::Method::GET, &url).await?;
			note = " (HEAD was refused; asked again with GET)";
		}
		hops += 1;
		let status = response.status();
		let location = response
			.headers()
			.get("location")
			.and_then(|value| value.to_str().ok())
			.map(str::to_string);
		let mut block = format!(
			"\n# {hops}  {url}\n{:?} {} {}{note}\n",
			response.version(),
			status.as_u16(),
			status.canonical_reason().unwrap_or("")
		);
		block.push_str(&headers_of(&response).join("\n"));
		block.push('\n');
		// The body is never read: the response ends here, unread.
		drop(response);
		if out.chars().count() + block.chars().count() > max_chars {
			unfollowed = Some(format!(
				"the output cap; {url} and any later hop(s) not shown"
			));
			break;
		}
		out.push_str(&block);
		if !status.is_redirection() {
			break;
		}
		let Some(location) = location else {
			break;
		};
		let next = match url.join(&location) {
			Ok(next) => next,
			Err(error) => {
				unfollowed = Some(format!(
					"a redirect to '{location}' that is not a URL ({error})"
				));
				break;
			}
		};
		if web::validate_http_url(&next).is_err() {
			unfollowed = Some(format!(
				"a redirect to '{next}', which is not an http/https URL this tool opens"
			));
			break;
		}
		if let Some((next_host, next_port)) = host_and_port(&next)
			&& let Err(refusal) = resolve_public(&next_host, next_port).await
		{
			unfollowed = Some(format!("a redirect to '{next}': {refusal}"));
			break;
		}
		url = next;
	}
	if hops == max_hops && unfollowed.is_none() {
		unfollowed = Some("the redirect limit; later hop(s) not followed".to_string());
	}
	if let Some(reason) = unfollowed {
		out.push_str(&format!("\n[... stopped at {reason}]\n"));
	}
	Ok(format!(
		"http_headers: url={requested} method={} hops={hops} body=read never{out}",
		method.as_str().to_lowercase()
	))
}

async fn send(
	client: &reqwest::Client,
	method: reqwest::Method,
	url: &Url,
) -> Result<reqwest::Response, ToolExecutionError> {
	tokio::time::timeout(http::TOTAL_TIMEOUT, async {
		client
			.request(method, url.clone())
			.header("user-agent", http::USER_AGENT)
			.send()
			.await
	})
	.await
	.map_err(|_| ToolExecutionError::other(format!("'{url}' did not answer in 30 seconds")))?
	.map_err(|e| ToolExecutionError::other(format!("request to '{url}' failed: {e}")))
}

#[cfg(test)]
mod tests {
	use super::*;
	use hickory_resolver::proto::rr::{
		Name,
		rdata::{A, AAAA, CNAME, NS, PTR},
	};
	use std::net::{Ipv4Addr, Ipv6Addr};

	fn response(status: u16, headers: &[(&str, &str)]) -> reqwest::Response {
		let mut builder = ::http::Response::builder().status(status);
		for (name, value) in headers {
			builder = builder.header(*name, *value);
		}
		reqwest::Response::from(builder.body(String::new()).unwrap())
	}

	#[test]
	fn private_and_reserved_addresses_are_not_public() {
		for refused in [
			"127.0.0.1",
			"10.1.2.3",
			"172.16.5.6",
			"192.168.1.1",
			"169.254.169.254",
			"0.0.0.0",
			"0.1.2.3",
			"100.64.0.1",
			"198.18.0.1",
			"255.255.255.255",
			"::1",
			"fe80::1",
			"fc00::1",
			"fd12::1",
			"fec0::1",
			"::ffff:127.0.0.1",
		] {
			let ip: IpAddr = refused.parse().unwrap();
			assert!(!is_public(ip), "{refused}");
		}
		for public in [
			"8.8.8.8",
			"1.1.1.1",
			"93.184.215.14",
			"2606:2800::1",
			"100.63.255.255",
			"100.128.0.1",
			"::ffff:8.8.8.8",
		] {
			let ip: IpAddr = public.parse().unwrap();
			assert!(is_public(ip), "{public}");
		}
	}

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

	#[test]
	fn two_names_are_compared_by_their_edits() {
		assert_eq!(edits("paypal.com", "paypal.com"), 0);
		assert_eq!(edits("paypa1.com", "paypal.com"), 1);
		assert_eq!(edits("paypal.net", "gmail.com"), 8);
		assert_eq!(edits("", "abc"), 3);
	}

	#[test]
	fn unix_time_becomes_a_date() {
		assert_eq!(date(0), "1970-01-01");
		assert_eq!(date(1_767_225_599), "2025-12-31");
		assert_eq!(date(1_767_225_600), "2026-01-01");
	}

	#[test]
	fn urls_give_a_lookup_host_and_cookie_headers_are_redacted() {
		let (host, port) =
			host_and_port(&Url::parse("https://example.com/a?b").unwrap()).unwrap();
		assert_eq!((host.as_str(), port), ("example.com", 443));
		let (host, port) =
			host_and_port(&Url::parse("http://[2606:2800::1]:8080/").unwrap()).unwrap();
		assert_eq!((host.as_str(), port), ("[2606:2800::1]", 8080));
		let (host, port) =
			host_and_port(&Url::parse("http://93.184.215.14/").unwrap()).unwrap();
		assert_eq!((host.as_str(), port), ("93.184.215.14", 80));
		let lines = headers_of(&response(
			301,
			&[
				("location", "https://example.com/"),
				("set-cookie", "sid=secret; Path=/"),
				("x-cache", "HIT"),
			],
		));
		assert_eq!(
			lines,
			[
				"location: https://example.com/",
				"set-cookie: [redacted, 1 header(s)]",
				"x-cache: HIT",
			]
		);
	}

	#[tokio::test]
	async fn the_pinned_resolver_answers_only_a_vetted_name() {
		use reqwest::dns::Resolve;
		let pinned = Pinned::default();
		pinned.vet("example.com", vec!["93.184.215.14:443".parse().unwrap()]);
		let answer: Vec<SocketAddr> = pinned
			.resolve("example.com".parse::<reqwest::dns::Name>().unwrap())
			.await
			.unwrap()
			.collect();
		assert_eq!(answer, vec!["93.184.215.14:443".parse().unwrap()]);
		let refused = pinned
			.resolve("other.com".parse::<reqwest::dns::Name>().unwrap())
			.await;
		assert!(refused.is_err());
	}

	#[tokio::test]
	#[ignore = "makes real network requests"]
	async fn live_lookups_against_example_com() {
		let dns = dns_lookup_exec(DnsLookupArgs {
			name: "example.com".to_string(),
			record_type: Some("MX".to_string()),
			resolver: Some("1.1.1.1".to_string()),
		})
		.await
		.expect("dns");
		println!("{dns}");
		assert!(dns.contains("MX    "), "{dns}");

		let cert = tls_cert_exec(TlsCertArgs {
			host: "example.com".to_string(),
			port: None,
		})
		.await
		.expect("tls");
		println!("{cert}");
		assert!(cert.contains("subject: CN=example.com"), "{cert}");

		let headers = http_headers_exec(HttpHeadersArgs {
			url: "http://example.com".to_string(),
			method: None,
			max_hops: None,
			max_chars: None,
		})
		.await
		.expect("http");
		println!("{headers}");
		assert!(
			headers.contains("HTTP/1.1 200 OK") || headers.contains("HTTP/2.0 200"),
			"{headers}"
		);
		assert!(
			!headers.contains("set-cookie: sid"),
			"cookies stay redacted"
		);

		let refused = http_headers_exec(HttpHeadersArgs {
			url: "http://127.0.0.1:9/".to_string(),
			method: None,
			max_hops: None,
			max_chars: None,
		})
		.await
		.expect_err("loopback is refused");
		assert!(refused.to_string().contains("refused"), "{refused}");
	}
}
