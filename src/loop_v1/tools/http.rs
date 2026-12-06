//! Bounded HTTP for the tools: one client, one timeout, one cap on what is read.
//!
//! Every tool that talks to a source goes through here, so that a request cannot hang past
//! [`TOTAL_TIMEOUT`], cannot read more than it says, and says the same thing about what it is.

use std::{
	collections::HashMap,
	pin::Pin,
	sync::{Arc, LazyLock, Mutex},
	time::{Duration, Instant},
};

use futures::StreamExt;
use reqwest::{Client, ClientBuilder, redirect::Policy};
use rig::tool::ToolExecutionError;
use serde_json::Value;
use url::Url;

/// What the tools say they are.
pub(crate) const USER_AGENT: &str = "refinery/1 (+https://github.com/)";
/// The whole of one request: connecting, sending and reading the body.
pub(crate) const TOTAL_TIMEOUT: Duration = Duration::from_secs(30);
/// The most one answer is read to, unless a tool says more.
pub(crate) const CAP: usize = 4 * 1024 * 1024;

/// The one client, built the first time a tool asks.
static CLIENT: LazyLock<Result<Client, String>> = LazyLock::new(|| {
	builder()
		.map_err(|e| e.to_string())?
		.redirect(Policy::limited(5))
		.build()
		.map_err(|e| format!("HTTP client setup failed: {e}"))
});

/// An HTTP client as the tools build it, before it is told where it may go.
pub(crate) fn builder() -> Result<ClientBuilder, ToolExecutionError> {
	crate::install_tls_provider();
	Ok(Client::builder()
		.user_agent(USER_AGENT)
		.connect_timeout(Duration::from_secs(10))
		.timeout(TOTAL_TIMEOUT)
		.gzip(true)
		.brotli(true)
		.deflate(true))
}

/// The shared client. It follows at most five redirects.
pub(crate) fn client() -> Result<&'static Client, ToolExecutionError> {
	CLIENT
		.as_ref()
		.map_err(|error| ToolExecutionError::other(error.clone()))
}

/// What came back from a request.
#[derive(Debug, Clone)]
pub(crate) struct Answer {
	pub status: u16,
	pub final_url: String,
	pub content_type: String,
	pub body: Vec<u8>,
	/// The body was longer than the cap, and only the first part was read.
	pub truncated: bool,
}

impl Answer {
	/// Whether the request was answered with success.
	pub(crate) fn ok(&self) -> bool {
		(200..300).contains(&self.status)
	}
}

/// A request that was answered, before its body is read.
pub(crate) struct Sent {
	pub status: u16,
	pub final_url: String,
	pub content_type: String,
	/// What a source with an allowance says is left of it for this address, when it says.
	pub remaining: Option<String>,
	stream: Pin<Box<dyn futures::Stream<Item = reqwest::Result<bytes::Bytes>> + Send>>,
}

/// Send a request with the tools' headers, and do not read the body yet: a tool may want to
/// know what kind of answer is coming before it says how much to read.
pub(crate) async fn send(
	request: reqwest::RequestBuilder,
	accept: &str,
) -> Result<Sent, ToolExecutionError> {
	let response = request
		.header("accept", accept)
		.send()
		.await
		// An address can hold a key, so the error's words are read through the keys.
		.map_err(|e| {
			ToolExecutionError::other(crate::loop_v1::keys::redacted(&format!(
				"request failed: {e}"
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
pub(crate) async fn read(sent: Sent, cap: usize) -> Result<Answer, ToolExecutionError> {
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
pub(crate) async fn get(
	url: &Url,
	accept: &str,
	headers: &[(&str, &str)],
) -> Result<Answer, ToolExecutionError> {
	Ok(counted(url, accept, headers).await?.0)
}

/// One GET as [`get`], with what the source says is left of its allowance for this address.
pub(crate) async fn counted(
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

/// One POST with a JSON body.
pub(crate) async fn post_json(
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
pub(crate) async fn daily(
	url: &Url,
	accept: &str,
	cap: usize,
	fresh_for: Duration,
) -> Result<Arc<Vec<u8>>, ToolExecutionError> {
	daily_with(url, accept, cap, fresh_for, &[]).await
}

/// [`daily`], carrying the headers a source asks every request to bring.
pub(crate) async fn daily_with(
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
pub(crate) fn refused(answer: &Answer) -> ToolExecutionError {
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
		crate::loop_v1::keys::redacted(&first_words(&answer.body, 200))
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
pub(crate) fn first_words(body: &[u8], max: usize) -> String {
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
pub(crate) fn json(answer: &Answer) -> Result<Value, ToolExecutionError> {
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
			crate::loop_v1::keys::redacted(&first_words(&answer.body, 160))
		))
	})
}

/// The type of a content type without its parameters: `text/html` for `text/html; charset=utf-8`.
pub(crate) fn mime(content_type: &str) -> String {
	content_type
		.split(';')
		.next()
		.unwrap_or("")
		.trim()
		.to_ascii_lowercase()
}

/// Whether a content type is one the tools do not read as text.
pub(crate) fn is_binary(content_type: &str) -> bool {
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
#[cfg(test)]
pub(crate) mod standin {
	use std::{
		io::{Read, Write},
		net::TcpListener,
		sync::{Arc, Mutex},
	};

	/// What one path answers. A redirect gives a `location` instead of a body.
	#[derive(Debug, Clone)]
	pub(crate) struct Route {
		pub path: &'static str,
		pub status: u16,
		pub content_type: &'static str,
		pub body: String,
		pub location: Option<String>,
		pub headers: Vec<(&'static str, &'static str)>,
	}

	/// A route that answers `body`.
	pub(crate) fn route(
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
		pub(crate) fn with_header(mut self, name: &'static str, value: &'static str) -> Self {
			self.headers.push((name, value));
			self
		}
	}

	/// The requests as they came: the request line, the headers that say something about the
	/// call, and the body.
	pub(crate) type Seen = Arc<Mutex<Vec<String>>>;

	/// Serve `routes` until the test is over. The first route whose path is asked answers; a
	/// path that no route names is a 404.
	pub(crate) fn serve(routes: Vec<Route>) -> (String, Seen) {
		let listener = TcpListener::bind("127.0.0.1:0").unwrap();
		let base = format!("http://{}", listener.local_addr().unwrap());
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
mod tests {
	use super::*;

	#[tokio::test]
	async fn a_daily_list_is_read_once_and_a_failed_read_is_not_kept() {
		let (base, seen) = standin::serve(vec![
			standin::route(
				"/list",
				200,
				"application/json",
				r#"{"vulnerabilities":[]}"#,
			),
			standin::route("/list-busy", 503, "text/plain", "later"),
		]);
		let list = Url::parse(&format!("{base}/list")).unwrap();
		let first = daily(&list, "application/json", CAP, Duration::from_secs(60))
			.await
			.unwrap();
		let again = daily(&list, "application/json", CAP, Duration::from_secs(60))
			.await
			.unwrap();
		assert_eq!(first, again);
		assert_eq!(
			seen.lock().unwrap().len(),
			1,
			"the second read is of the copy"
		);

		let busy = Url::parse(&format!("{base}/list-busy")).unwrap();
		for _ in 0..2 {
			let said = daily(&busy, "application/json", CAP, Duration::from_secs(60))
				.await
				.expect_err("a refusal");
			assert!(said.to_string().contains("answered 503"), "{said}");
		}
		assert_eq!(
			seen.lock().unwrap().len(),
			3,
			"a failed read is asked again"
		);
	}

	#[test]
	fn a_type_is_read_without_its_parameters() {
		assert_eq!(mime("Text/HTML; charset=utf-8"), "text/html");
		assert_eq!(mime(""), "");
		assert!(is_binary("application/zip"));
		assert!(!is_binary("application/json; charset=utf-8"));
		assert!(!is_binary("application/rss+xml"));
		assert!(!is_binary(""));
	}

	#[test]
	fn the_first_words_are_one_cut_line() {
		assert_eq!(
			first_words(b"  <html>\n <body>no</body>  ", 200),
			"<html> <body>no</body>"
		);
		assert_eq!(first_words("ééééé".as_bytes(), 3), "ééé…");
		assert_eq!(first_words(b"\xff\xfe broken", 40), "�� broken");
	}

	#[test]
	fn a_refusal_names_the_host_and_status_and_never_a_key() {
		let answer = Answer {
			status: 401,
			final_url: "https://api.test/v1/x?x-api-key=SECRET123".to_string(),
			content_type: "application/json".to_string(),
			body: b"{\"message\":\"Invalid key SECRET123\"}".to_vec(),
			truncated: false,
		};
		let said = refused(&answer).to_string();
		assert!(
			said.starts_with("api.test answered 401 (a key may be missing"),
			"{said}"
		);
		// The body is shown as the source sent it; the query is not repeated.
		assert!(!said.contains("x-api-key"), "{said}");
	}
}
