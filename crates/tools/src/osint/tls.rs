//! `tls_cert`: the certificate chain a host presents, read as it comes and not verified.

use std::{
	net::IpAddr,
	sync::Arc,
	time::{Duration, SystemTime, UNIX_EPOCH},
};

use rig::tool::{Tool, ToolContext, ToolExecutionError};
use rustls::{
	DigitallySignedStruct, ProtocolVersion, SignatureScheme,
	client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
	pki_types::{CertificateDer, ServerName, UnixTime},
};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use x509_parser::{
	objects::{oid_registry, oid2sn},
	prelude::*,
};

use super::headers::resolve_public;
use super::{civil_from_days, cut};

const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(15);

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

pub(super) fn tls_host(raw: &str) -> Result<(String, Option<IpAddr>), ToolExecutionError> {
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
	refinery_base::install_tls_provider();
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

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn unix_time_becomes_a_date() {
		assert_eq!(date(0), "1970-01-01");
		assert_eq!(date(1_767_225_599), "2025-12-31");
		assert_eq!(date(1_767_225_600), "2026-01-01");
	}
}
