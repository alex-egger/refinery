//! Bounded HTTP for the tools: one client, one timeout, one cap on what is read.
//!
//! Every tool that talks to a source goes through here, so that a request cannot hang past
//! [`TOTAL_TIMEOUT`], cannot read more than it says, and says the same thing about what it is.

use std::{pin::Pin, sync::LazyLock, time::Duration};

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
		.map_err(|e| ToolExecutionError::other(format!("request failed: {e}")))?;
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
	Ok(Sent {
		status,
		final_url,
		content_type,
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
	let mut request = client()?.get(url.as_str());
	for (name, value) in headers {
		request = request.header(*name, *value);
	}
	read(send(request, accept).await?, CAP).await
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

#[cfg(test)]
mod tests {
	use super::*;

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
