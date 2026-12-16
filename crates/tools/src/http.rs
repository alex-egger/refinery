//! Bounded HTTP for the tools: one timeout, one cap on what is read, and one rule on where a
//! request may go.
//!
//! Every tool that talks to a source goes through here, so that a request cannot hang past
//! [`TOTAL_TIMEOUT`], cannot read more than it says, and says the same thing about what it is.
//!
//! There are two clients. The shared one goes wherever a source is configured to be. The guarded
//! one is for a URL whose host the model named — `web_fetch`, `feed_read`, `watch` — and reaches
//! the public internet only: see [`guarded`].

use std::{
	collections::HashMap,
	error::Error as StdError,
	net::{IpAddr, SocketAddr},
	pin::Pin,
	sync::{Arc, LazyLock, Mutex},
	time::{Duration, Instant},
};

use futures::StreamExt;
use refinery_base::Error;
use refinery_base::error::Context as _;
use reqwest::{Client, ClientBuilder, redirect::Policy};
use rig::tool::ToolExecutionError;
use serde_json::Value;
use tokio::net::lookup_host;
use url::{Host, Url};

/// What the tools say they are.
pub const USER_AGENT: &str = "refinery/1 (+https://github.com/)";
/// The whole of one request: connecting, sending and reading the body.
pub const TOTAL_TIMEOUT: Duration = Duration::from_secs(30);
/// The most one answer is read to, unless a tool says more.
pub const CAP: usize = 4 * 1024 * 1024;
/// The most redirects a request follows.
const MAX_HOPS: usize = 5;
/// How long a name gets to resolve before the request is given up on.
const RESOLVE_TIMEOUT: Duration = Duration::from_secs(5);
/// Whether this build's guarded client is guarded. A test of these tools binds a source on
/// loopback and asks a tool for it, so the guard is left out of that build; a test that wants the
/// guard builds its own client with [`guarded`], and one builds the shared client the way a
/// release does, through [`public_client_build`], so the two are the same code.
const GUARDED: bool = !cfg!(test);

/// The one client, built the first time a tool asks.
static CLIENT: LazyLock<Result<Client, Error>> = LazyLock::new(|| {
	builder()?
		.redirect(Policy::limited(MAX_HOPS))
		.build()
		.context("HTTP client setup failed")
});

/// The client for a URL whose host the model named, built the first time one is asked for.
static PUBLIC_CLIENT: LazyLock<Result<Client, Error>> =
	LazyLock::new(|| public_client_build(GUARDED));

/// [`public_client`]'s client for a build that guards it or that does not: guarded, it reaches
/// the public internet only ([`guarded`]); not, it follows at most [`MAX_HOPS`] redirects.
fn public_client_build(guarded_build: bool) -> Result<Client, Error> {
	let builder = builder()?;
	let builder = if guarded_build {
		guarded(builder)
	} else {
		builder.redirect(Policy::limited(MAX_HOPS))
	};
	builder.build().context("HTTP client setup failed")
}

/// An HTTP client as the tools build it, before it is told where it may go.
pub fn builder() -> Result<ClientBuilder, ToolExecutionError> {
	refinery_base::install_tls_provider();
	Ok(Client::builder()
		.user_agent(USER_AGENT)
		.connect_timeout(Duration::from_secs(10))
		.timeout(TOTAL_TIMEOUT)
		.gzip(true)
		.brotli(true)
		.deflate(true))
}

/// The shared client. It follows at most five redirects.
pub fn client() -> Result<&'static Client, ToolExecutionError> {
	CLIENT.as_ref().map_err(|error| (error.clone()).into())
}

/// The client for a URL whose host the model named. It reaches the public internet only, and uses
/// no proxy: see [`guarded`].
pub fn public_client() -> Result<&'static Client, ToolExecutionError> {
	PUBLIC_CLIENT
		.as_ref()
		.map_err(|error| (error.clone()).into())
}

/// Make a client one that may only reach the public internet.
///
/// A name is resolved here, and refused whole when any address it answers with would reach this
/// machine or a network behind it; the connection is then made to exactly those addresses, so a
/// name cannot be pointed inward between the check and the connect. A redirect to an address
/// written that way is refused. And no proxy stands between this and the name: with one, the
/// destination is resolved on the proxy's side, where it cannot be vetted.
pub fn guarded(builder: ClientBuilder) -> ClientBuilder {
	builder
		.redirect(redirects())
		.dns_resolver(Arc::new(PublicOnly))
		.no_proxy()
}

/// Redirects for a guarded client: at most [`MAX_HOPS`], as the shared client follows, and never to
/// a host written as an address that would reach this machine or a network behind it. The name of
/// a hop is the resolver's to refuse.
fn redirects() -> Policy {
	let limited = Policy::limited(MAX_HOPS);
	Policy::custom(move |attempt| match refuse_private_literal(attempt.url()) {
		Ok(()) => limited.redirect(attempt),
		Err(refusal) => attempt.error(refusal),
	})
}

/// Answers a name with its public addresses and nothing else, so the connection is made to the
/// addresses that were vetted.
#[derive(Debug, Default)]
struct PublicOnly;

impl reqwest::dns::Resolve for PublicOnly {
	fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
		let host = name.as_str().to_string();
		Box::pin(async move {
			// Port 0: the request's own port replaces it, as it does for reqwest's resolver.
			let resolved =
				tokio::time::timeout(RESOLVE_TIMEOUT, lookup_host((host.as_str(), 0))).await;
			let addresses = match resolved {
				Ok(Ok(addresses)) => addresses.collect(),
				Ok(Err(error)) => {
					return Err(format!("'{host}' did not resolve: {error}").into());
				}
				Err(_) => {
					return Err(
						format!("'{host}' did not resolve in {RESOLVE_TIMEOUT:?}").into()
					);
				}
			};
			match vetted(&host, addresses) {
				Ok(addresses) => Ok(Box::new(addresses.into_iter()) as reqwest::dns::Addrs),
				Err(refusal) => Err(refusal.into()),
			}
		})
	}
}

/// The addresses a name may be answered with, or why it is refused: a name with any address that
/// would reach this machine or a network behind it is refused whole.
fn vetted(host: &str, addresses: Vec<SocketAddr>) -> Result<Vec<SocketAddr>, Error> {
	if addresses.is_empty() {
		return Err(format!("'{host}' has no address").into());
	}
	if let Some(refused) = addresses.iter().find(|address| !is_public(address.ip())) {
		return Err(format!(
			"refused: '{host}' resolves to {}, which is a loopback, private, link-local or reserved address; this tool only reaches the public internet",
			refused.ip()
		).into());
	}
	Ok(addresses)
}

/// Why a URL written with this host is not one a guarded client opens: the host is an address that
/// would reach this machine or a network behind it. A name is not judged here — the resolver is,
/// on the addresses it answers with.
pub(crate) fn refuse_private_literal(url: &Url) -> Result<(), Error> {
	let ip = match url.host() {
		Some(Host::Ipv4(ip)) => IpAddr::V4(ip),
		Some(Host::Ipv6(ip)) => IpAddr::V6(ip),
		Some(Host::Domain(_)) | None => return Ok(()),
	};
	if is_public(ip) {
		return Ok(());
	}
	Err(format!(
		"refused: {url} is a loopback, private, link-local or reserved address; this tool only reaches the public internet"
	).into())
}

/// Whether an address can only be somewhere on the public internet.
pub(crate) fn is_public(ip: IpAddr) -> bool {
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
			// 2001:db8::/32 and 3fff::/20 are for documentation. The /20 fixes the top nibble of
			// the third group to zero, so the range runs to 3fff:0fff and no further.
			let documented = (octets[..4] == [0x20, 0x01, 0x0d, 0xb8])
				|| (octets[..2] == [0x3f, 0xff] && (octets[2] & 0xf0) == 0x00);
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

/// What came back from a request.
#[derive(Debug, Clone)]
pub struct Answer {
	pub status: u16,
	pub final_url: String,
	pub content_type: String,
	pub body: Vec<u8>,
	/// The body was longer than the cap, and only the first part was read.
	pub truncated: bool,
}

impl Answer {
	/// Whether the request was answered with success.
	pub fn ok(&self) -> bool {
		(200..300).contains(&self.status)
	}
}

/// A request that was answered, before its body is read.
pub struct Sent {
	pub status: u16,
	pub final_url: String,
	pub content_type: String,
	/// What a source with an allowance says is left of it for this address, when it says.
	pub remaining: Option<String>,
	stream: Pin<Box<dyn futures::Stream<Item = reqwest::Result<bytes::Bytes>> + Send>>,
}

/// Send a request with the tools' headers, and do not read the body yet: a tool may want to
/// know what kind of answer is coming before it says how much to read.
pub fn send<'a>(
	request: reqwest::RequestBuilder,
	accept: &'a str,
) -> refinery_base::BoxedFuture<'a, Result<Sent, ToolExecutionError>> {
	std::boxed::Box::pin(send_chain(request, accept))
}

async fn send_chain(
	request: reqwest::RequestBuilder,
	accept: &str,
) -> Result<Sent, ToolExecutionError> {
	let response = request
		.header("accept", accept)
		.send()
		.await
		// An address can hold a key, so the error's words are read through the keys.
		.map_err(|e| {
			ToolExecutionError::other(refinery_base::keys::redacted(&format!(
				"request failed: {}",
				because(&e)
			)))
		})?;
	let final_url = response.url().to_string();
	let status = response.status().as_u16();
	let content_type = response
		.headers()
		.get("content-type")
		.and_then(|value| value.to_str().ok())
		.unwrap_or("")
		.chars()
		.take(120)
		.collect::<String>();
	let remaining = response
		.headers()
		.get("x-rate-limit-remaining")
		.and_then(|value| value.to_str().ok())
		.map(str::to_string);
	Ok(Sent {
		status,
		final_url,
		content_type,
		remaining,
		stream: Box::pin(response.bytes_stream()),
	})
}

/// Read an answer's body, up to `cap` bytes.
pub async fn read(sent: Sent, cap: usize) -> Result<Answer, ToolExecutionError> {
	let Sent {
		status,
		final_url,
		content_type,
		mut stream,
		..
	} = sent;
	let mut body = Vec::new();
	let mut truncated = false;
	while let Some(chunk) = stream.next().await {
		let chunk = chunk
			.map_err(|e| ToolExecutionError::other(format!("response read failed: {e}")))?;
		let remaining = cap.saturating_sub(body.len());
		let take = remaining.min(chunk.len());
		body.extend_from_slice(&chunk[..take]);
		if take < chunk.len() || body.len() == cap {
			truncated = true;
			break;
		}
	}
	Ok(Answer {
		status,
		final_url,
		content_type,
		body,
		truncated,
	})
}

/// One GET, with the headers a source asks for, read up to [`CAP`].
pub async fn get(
	url: &Url,
	accept: &str,
	headers: &[(&str, &str)],
) -> Result<Answer, ToolExecutionError> {
	Ok(counted(url, accept, headers).await?.0)
}

/// One GET, kept only when the host answered with success. Any other status is refused here,
/// in the host's own words and with the first of what it said. A tool that reads the answer
/// another way, or has a refusal of its own for a status, calls [`get`] and [`refused`] itself.
pub async fn ask(
	url: &Url,
	accept: &str,
	headers: &[(&str, &str)],
) -> Result<Answer, ToolExecutionError> {
	let answer = get(url, accept, headers).await?;
	if answer.ok() {
		Ok(answer)
	} else {
		Err(refused(&answer))
	}
}

/// One GET as [`get`], with what the source says is left of its allowance for this address.
pub async fn counted(
	url: &Url,
	accept: &str,
	headers: &[(&str, &str)],
) -> Result<(Answer, Option<String>), ToolExecutionError> {
	let mut request = client()?.get(url.as_str());
	for (name, value) in headers {
		request = request.header(*name, *value);
	}
	let sent = send(request, accept).await?;
	let remaining = sent.remaining.clone();
	Ok((read(sent, CAP).await?, remaining))
}

/// One GET of a URL whose host the model named, read up to [`CAP`]: the guarded client, and an
/// address this machine or a network behind it answers refused before anything is sent.
pub async fn public_get(
	url: &Url,
	accept: &str,
	headers: &[(&str, &str)],
) -> Result<Answer, ToolExecutionError> {
	let mut request = public_client()?.get(url.as_str());
	for (name, value) in headers {
		request = request.header(*name, *value);
	}
	read(public_send(url, request, accept).await?, CAP).await
}

/// One request of a URL whose host the model named, its body not read yet.
pub async fn public_send(
	url: &Url,
	request: reqwest::RequestBuilder,
	accept: &str,
) -> Result<Sent, ToolExecutionError> {
	if GUARDED && let Err(refusal) = refuse_private_literal(url) {
		return Err((refusal).into());
	}
	send(request, accept).await
}

/// What went wrong, with what caused it: reqwest's own words name the stage, and the cause is
/// where a refusal to go somewhere is said.
fn because(error: &reqwest::Error) -> String {
	let mut message = error.to_string();
	let mut cause = error.source();
	for _ in 0..6 {
		let Some(next) = cause else {
			break;
		};
		let words = next.to_string();
		if !words.is_empty() && !message.contains(&words) {
			message.push_str(": ");
			message.push_str(&words);
		}
		cause = next.source();
	}
	message
}

/// One POST with a JSON body.
pub fn post_json<'a>(
	url: &'a Url,
	body: &'a Value,
	headers: &'a [(&'a str, &'a str)],
) -> refinery_base::BoxedFuture<'a, Result<Answer, ToolExecutionError>> {
	std::boxed::Box::pin(post_json_chain(url, body, headers))
}

async fn post_json_chain(
	url: &Url,
	body: &Value,
	headers: &[(&str, &str)],
) -> Result<Answer, ToolExecutionError> {
	let mut request = client()?
		.post(url.as_str())
		.header("content-type", "application/json")
		.body(serde_json::to_vec(body).map_err(|e| {
			ToolExecutionError::other(format!("the request could not be encoded: {e}"))
		})?);
	for (name, value) in headers {
		request = request.header(*name, *value);
	}
	read(send(request, "application/json, */*;q=0.1").await?, CAP).await
}

/// What a list looked like when it was last read, for this process.
type Kept = (Instant, Arc<Vec<u8>>);

static DAILY: LazyLock<Mutex<HashMap<String, Kept>>> =
	LazyLock::new(|| Mutex::new(HashMap::new()));

/// A list that changes by the day: read once, and then as it was read until the process ends.
/// A read that failed is not kept.
pub async fn daily(
	url: &Url,
	accept: &str,
	cap: usize,
	fresh_for: Duration,
) -> Result<Arc<Vec<u8>>, ToolExecutionError> {
	daily_with(url, accept, cap, fresh_for, &[]).await
}

/// [`daily`], carrying the headers a source asks every request to bring.
pub async fn daily_with(
	url: &Url,
	accept: &str,
	cap: usize,
	fresh_for: Duration,
	headers: &[(&str, &str)],
) -> Result<Arc<Vec<u8>>, ToolExecutionError> {
	let asked = url.to_string();
	let kept = DAILY
		.lock()
		.unwrap_or_else(|error| error.into_inner())
		.get(&asked)
		.filter(|(read_at, _)| read_at.elapsed() < fresh_for)
		.map(|(_, body)| Arc::clone(body));
	if let Some(body) = kept {
		return Ok(body);
	}
	let mut request = client()?.get(url.as_str());
	for (name, value) in headers {
		request = request.header(*name, *value);
	}
	let answer = read(send(request, accept).await?, cap).await?;
	if !answer.ok() {
		return Err(refused(&answer));
	}
	let body = Arc::new(answer.body);
	DAILY
		.lock()
		.unwrap_or_else(|error| error.into_inner())
		.insert(asked, (Instant::now(), Arc::clone(&body)));
	Ok(body)
}

/// Why an answer cannot be used: the status, where it came from, and its first words. A key
/// that is wrong or missing shows as its status and nothing of the key.
pub fn refused(answer: &Answer) -> ToolExecutionError {
	let host = Url::parse(&answer.final_url)
		.ok()
		.and_then(|url| url.host_str().map(str::to_string))
		.unwrap_or_else(|| answer.final_url.clone());
	ToolExecutionError::other(format!(
		"{} answered {}{}: {}",
		host,
		answer.status,
		hint(answer.status),
		// A source that refuses sometimes says the key back.
		refinery_base::keys::redacted(&first_words(&answer.body, 200))
	))
}

fn hint(status: u16) -> &'static str {
	match status {
		401 | 403 => {
			" (a key may be missing, wrong or not allowed; see [keys] in the configuration)"
		}
		404 => " (nothing is at this address)",
		429 => " (the source is limiting its answers; wait and ask again)",
		_ => "",
	}
}

/// The first words of a body, whatever its encoding, on one line.
pub fn first_words(body: &[u8], max: usize) -> String {
	let text = String::from_utf8_lossy(body);
	let line: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
	let mut cut: String = line.chars().take(max).collect();
	if cut.chars().count() < line.chars().count() {
		cut.push('…');
	}
	cut
}

/// The answer's body as JSON. One that is not a success, or not JSON, is refused with its first
/// words.
pub fn json(answer: &Answer) -> Result<Value, ToolExecutionError> {
	if !answer.ok() {
		return Err(refused(answer));
	}
	serde_json::from_slice(&answer.body).map_err(|error| {
		let kind = mime(&answer.content_type);
		ToolExecutionError::other(format!(
			"the answer is {} ({error}): {}",
			if kind.is_empty() {
				"not JSON".to_string()
			} else {
				format!("{kind}, not JSON")
			},
			refinery_base::keys::redacted(&first_words(&answer.body, 160))
		))
	})
}

/// The type of a content type without its parameters: `text/html` for `text/html; charset=utf-8`.
pub fn mime(content_type: &str) -> String {
	content_type
		.split(';')
		.next()
		.unwrap_or("")
		.trim()
		.to_ascii_lowercase()
}

/// Whether a content type is one the tools do not read as text.
pub fn is_binary(content_type: &str) -> bool {
	let mime = mime(content_type);
	!mime.is_empty()
		&& !mime.starts_with("text/")
		&& !mime.contains("json")
		&& !mime.contains("xml")
		&& !mime.contains("javascript")
		&& !mime.contains("html")
		&& !mime.contains("x-www-form-urlencoded")
}

/// A source on this machine, for a test of a tool that asks one.
///
/// What is answered depends on the path. The requests come back as they came, so a test can
/// read what was asked and with which headers. A test gives its tool this address in place of
/// the real one's, and nothing is asked of the network.
#[cfg(any(test, feature = "test-support"))]
#[allow(dead_code)]
pub mod standin {
	use std::{
		io::{Read, Write},
		net::TcpListener,
		sync::{Arc, Mutex},
	};

	/// What one path answers. A redirect gives a `location` instead of a body.
	#[derive(Debug, Clone)]
	pub struct Route {
		pub path: &'static str,
		pub status: u16,
		pub content_type: &'static str,
		pub body: String,
		pub location: Option<String>,
		pub headers: Vec<(&'static str, &'static str)>,
	}

	/// A route that answers `body`.
	pub fn route(
		path: &'static str,
		status: u16,
		content_type: &'static str,
		body: &str,
	) -> Route {
		Route {
			path,
			status,
			content_type,
			body: body.to_string(),
			location: None,
			headers: Vec::new(),
		}
	}

	impl Route {
		/// The same route, answering with one header more, as a source that says what is left of
		/// an allowance does.
		#[cfg(test)]
		pub(crate) fn with_header(mut self, name: &'static str, value: &'static str) -> Self {
			self.headers.push((name, value));
			self
		}
	}

	/// The requests as they came: the request line, the headers that say something about the
	/// call, and the body.
	pub type Seen = Arc<Mutex<Vec<String>>>;

	/// Serve `routes` until the test is over. The first route whose path is asked answers; a
	/// path that no route names is a 404.
	pub fn serve(routes: Vec<Route>) -> (String, Seen) {
		let listener = match TcpListener::bind("127.0.0.1:0") {
			Ok(listener) => listener,
			Err(error) => refinery_base::invariant(&format!(
				"a test server could not take a local port: {error}"
			)),
		};
		let base = match listener.local_addr() {
			Ok(address) => format!("http://{address}"),
			Err(error) => refinery_base::invariant(&format!(
				"a test server could not name the port it took: {error}"
			)),
		};
		let seen: Seen = Arc::new(Mutex::new(Vec::new()));
		let log = Arc::clone(&seen);
		std::thread::spawn(move || {
			// Until the test is over: a test asks for as many as it asks for.
			for stream in listener.incoming() {
				let Ok(mut stream) = stream else {
					break;
				};
				let Some((line, headers, body)) = read(&mut stream) else {
					continue;
				};
				let path = path_of(&line).to_string();
				let named: Vec<String> = headers
					.iter()
					.filter(|(name, _)| {
						!matches!(
							name.as_str(),
							"host"
								| "accept"
								| "accept-encoding"
								| "content-length"
								| "connection"
						)
					})
					.map(|(name, value)| format!("{name}: {value}"))
					.collect();
				log.lock()
					.unwrap_or_else(|error| error.into_inner())
					.push(format!("{line} | {} | {body}", named.join("; ")));
				let answer = routes
					.iter()
					.find(|route| route.path == path)
					.map(|route| {
						(
							route.status,
							route.content_type.to_string(),
							route.body.clone(),
							route
								.location
								.clone()
								.map(|to| format!("Location: {to}\r\n"))
								.unwrap_or_default()
								+ &route
									.headers
									.iter()
									.map(|(name, value)| format!("{name}: {value}\r\n"))
									.collect::<String>(),
						)
					})
					.unwrap_or((
						404,
						"text/plain".to_string(),
						"nothing here".to_string(),
						String::new(),
					));
				let _ = write!(
					stream,
					"HTTP/1.1 {} X\r\nContent-Type: {}\r\n{}Content-Length: {}\r\nConnection: close\r\n\r\n{}",
					answer.0,
					answer.1,
					answer.3,
					answer.2.len(),
					answer.2
				);
			}
		});
		(base, seen)
	}

	/// A request as the stand-in read it: the request line, the headers by lower-case name,
	/// and the body.
	type Request = (String, Vec<(String, String)>, String);

	/// One request: its request line, its headers by lower-case name, and its body.
	fn read(stream: &mut std::net::TcpStream) -> Option<Request> {
		let mut request = Vec::new();
		let mut buffer = [0; 8192];
		let head = loop {
			if let Some(at) = request.windows(4).position(|part| part == b"\r\n\r\n") {
				break at + 4;
			}
			let got = stream.read(&mut buffer).ok()?;
			if got == 0 {
				return None;
			}
			request.extend_from_slice(&buffer[..got]);
		};
		let text = String::from_utf8_lossy(&request[..head]).into_owned();
		let mut lines = text.split("\r\n");
		let line = lines.next().unwrap_or("").to_string();
		let headers: Vec<(String, String)> = lines
			.filter_map(|header| header.split_once(':'))
			.map(|(name, value)| (name.trim().to_ascii_lowercase(), value.trim().to_string()))
			.collect();
		let wanted: usize = headers
			.iter()
			.find(|(name, _)| name == "content-length")
			.and_then(|(_, value)| value.parse().ok())
			.unwrap_or(0);
		while request.len() < head + wanted {
			let got = stream.read(&mut buffer).ok()?;
			if got == 0 {
				break;
			}
			request.extend_from_slice(&buffer[..got]);
		}
		Some((
			line,
			headers,
			String::from_utf8_lossy(&request[head..]).into_owned(),
		))
	}

	/// The path a request line asks for, without its query.
	fn path_of(line: &str) -> &str {
		line.split_whitespace()
			.nth(1)
			.unwrap_or("")
			.split('?')
			.next()
			.unwrap_or("")
	}

	#[tokio::test]
	async fn a_request_comes_back_as_it_came() {
		use url::Url;

		let (base, seen) = serve(vec![route("/x", 200, "text/plain", "ok")]);
		let answer = super::get(
			&Url::parse(&format!("{base}/x?q=1")).unwrap(),
			"text/plain",
			&[("x-extra", "1")],
		)
		.await
		.unwrap();
		assert_eq!(answer.body, b"ok");
		let asked = seen.lock().unwrap().clone();
		assert_eq!(
			asked[0],
			format!(
				"GET /x?q=1 HTTP/1.1 | x-extra: 1; user-agent: {} | ",
				super::USER_AGENT
			)
		);
		// A path that no route names is a 404.
		let status = super::get(
			&Url::parse(&format!("{base}/y")).unwrap(),
			"text/plain",
			&[],
		)
		.await
		.unwrap()
		.status;
		assert_eq!(status, 404);
	}
}

#[cfg(test)]
mod tests;
