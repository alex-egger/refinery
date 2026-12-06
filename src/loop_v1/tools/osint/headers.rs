//! `http_headers`: the status line and headers of a URL's redirects, the body never read.

use std::{
	collections::HashMap,
	net::SocketAddr,
	sync::{Arc, Mutex},
	time::Duration,
};

use rig::tool::{Tool, ToolContext, ToolExecutionError};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::net::lookup_host;
use url::{Host, Url};

use super::{cut, is_public};
use crate::loop_v1::tools::{http, web};

const RESOLVE_TIMEOUT: Duration = Duration::from_secs(5);

const MAX_HOPS: usize = 10;

const DEFAULT_HOPS: usize = 8;

const HEADERS_PER_HOP: usize = 40;

const HEADER_VALUE_CHARS: usize = 240;

const DEFAULT_MAX_CHARS: usize = 12_000;

const MAX_CHARS: usize = 40_000;

/// Shown as a count only: these carry sessions and credentials.
const REDACTED: [&str; 4] = [
	"set-cookie",
	"cookie",
	"authorization",
	"proxy-authorization",
];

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
pub(super) async fn resolve_public(
	host: &str,
	port: u16,
) -> Result<Vec<SocketAddr>, ToolExecutionError> {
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

	fn response(status: u16, headers: &[(&str, &str)]) -> reqwest::Response {
		let mut builder = ::http::Response::builder().status(status);
		for (name, value) in headers {
			builder = builder.header(*name, *value);
		}
		reqwest::Response::from(builder.body(String::new()).unwrap())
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
}
