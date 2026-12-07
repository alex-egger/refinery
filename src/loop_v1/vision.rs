//! The vision model on this machine, and what it says of a picture.
//!
//! [`crate::loop_v1::models`] puts a small LFM2.5-VL on this machine, and [`crate::loop_v1::local`]
//! serves it the way it serves the chat model: mistral.rs on the port above the chat model's,
//! started the first time a picture is read, found as it is where one answers there already, and
//! stopped with the session. It is a small model, and what it says of a picture can be wrong, a
//! small one more than most; wherever its reading is passed on, that word goes with it.

use std::time::Duration;

use rig::message::{DocumentSourceKind, MimeType, UserContent};
use serde_json::{Value, json};
use tokio::sync::Mutex;

use crate::loop_v1::clipboard::ClipboardImage;
use crate::loop_v1::local::{LocalServer, vision_base_url};
use crate::loop_v1::models;

/// What is asked when the question is not named.
const PLAIN_QUESTION: &str = "What is in this picture? Answer in a few short sentences.";
/// How much of a reading one call may answer with.
const MAX_TOKENS: u64 = 300;
/// How long one reading gets. The model is small, but a large picture on a slow machine takes a
/// while to be read, and a half answer is no answer.
const READ_TIMEOUT: Duration = Duration::from_secs(5 * 60);
/// How long a body's first line may be when it is said: about a screen row.
const ROW: usize = 240;

/// The server for the vision model, kept so that two pictures read at once do not both start
/// one, and so that [`stop`] can end it with the session. Readings are taken one at a time,
/// under the same lock; one small model answers them in order.
static SERVER: Mutex<Option<LocalServer>> = Mutex::const_new(None);

/// What the vision model said of a picture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Reading {
	/// What it says it sees.
	pub text: String,
	pub prompt_tokens: u64,
	pub completion_tokens: u64,
}

/// Ask the vision model on this machine what is in `picture`: `question` when there is one, and
/// otherwise what is in the picture. The model is assumed to be on this machine; the caller has
/// looked. The server is started the first time, and kept for the session.
pub(crate) async fn read(
	picture: &ClipboardImage,
	question: Option<&str>,
) -> Result<Reading, String> {
	let mut serving = SERVER.lock().await;
	if serving.is_none() {
		let dir = models::vision_dir()?;
		*serving = Some(LocalServer::start_vision(&dir).await?);
	}
	let server = serving
		.as_ref()
		.expect("the server is here once it is started");
	ask(&vision_base_url(), server.serving(), picture, question).await
}

/// Stop the server this session started. One that was already running is left as it was. A
/// reading still going on is waited for, so the engine is not stopped under it.
pub(crate) async fn stop() {
	*SERVER.lock().await = None;
}

/// The same for a session ending without a moment to wait in: the server is let go where nothing
/// is being read, and left where something is.
pub(crate) fn let_go() {
	if let Ok(mut held) = SERVER.try_lock() {
		*held = None;
	}
}

/// One call of a vision server: the picture as a data URL, the question as the text, and the
/// reading with what the call counted. The base URL and the model id are taken as they are
/// given, so that the tests can ask a fake server.
pub(crate) async fn ask(
	base: &str,
	serving: &str,
	picture: &ClipboardImage,
	question: Option<&str>,
) -> Result<Reading, String> {
	let asked = question
		.map(str::trim)
		.filter(|asked| !asked.is_empty())
		.unwrap_or(PLAIN_QUESTION);
	let (data, mime) = encoded(picture)?;
	let request = json!({"model": serving, "messages": [{"role": "user", "content": [
		{"type": "image_url", "image_url": {"url": format!("data:{mime};base64,{data}")}},
		{"type": "text", "text": asked},
	]}], "max_tokens": MAX_TOKENS, "temperature": 0});
	crate::install_tls_provider();
	let client = reqwest::Client::builder()
		// A proxy in the environment is for the internet, not for this machine.
		.no_proxy()
		.connect_timeout(Duration::from_secs(2))
		.timeout(READ_TIMEOUT)
		.build()
		.map_err(|error| {
			format!("the client for the vision model would not start: {error}")
		})?;
	let response = client
		.post(format!("{base}/chat/completions"))
		.json(&request)
		.send()
		.await
		.map_err(|error| not_answered(base, error))?;
	let status = response.status();
	let body = response
		.bytes()
		.await
		.map_err(|error| not_answered(base, error))?;
	if !status.is_success() {
		return Err(format!(
			"the vision model answered {status}: {}",
			first_line(&body)
		));
	}
	said(&body)
}

/// What a model's answer carries, read out of the one shape this engine writes it in.
fn said(body: &[u8]) -> Result<Reading, String> {
	let found: Value =
		serde_json::from_slice(body).map_err(|error| unreadable(&error.to_string(), body))?;
	let text = found["choices"][0]["message"]["content"]
		.as_str()
		.map(str::trim)
		.ok_or_else(|| unreadable("no reading in it", body))?
		.to_string();
	if text.is_empty() {
		return Err("the vision model said nothing of the picture".to_string());
	}
	let counted = &found["usage"];
	let prompt_tokens = counted["prompt_tokens"]
		.as_u64()
		.ok_or_else(|| unreadable("no count of the picture's tokens in it", body))?;
	let completion_tokens = counted["completion_tokens"]
		.as_u64()
		.ok_or_else(|| unreadable("no count of the answer's tokens in it", body))?;
	Ok(Reading {
		text,
		prompt_tokens,
		completion_tokens,
	})
}

/// The picture as the request carries it: base64 of its bytes, and its kind as a MIME string.
fn encoded(picture: &ClipboardImage) -> Result<(String, &'static str), String> {
	let UserContent::Image(part) = picture.to_content() else {
		return Err("the picture could not be shaped for the vision model".to_string());
	};
	let DocumentSourceKind::Base64(data) = part.data else {
		return Err("the picture could not be encoded for the vision model".to_string());
	};
	let mime = part
		.media_type
		.map(|kind| kind.to_mime_type())
		.unwrap_or("application/octet-stream");
	Ok((data, mime))
}

/// Why nothing came back from a server that was asked: out of time, or out of reach.
fn not_answered(base: &str, error: reqwest::Error) -> String {
	if error.is_timeout() {
		format!(
			"the vision model did not answer in {}s; a large picture on a slow machine takes a \
			 while, and this had run out",
			READ_TIMEOUT.as_secs()
		)
	} else {
		format!("the vision model could not be asked at {base}: {error}")
	}
}

/// The first line a body holds, cut to a screen row, the way `image::local` says an engine's
/// last line.
fn first_line(body: &[u8]) -> String {
	let text = String::from_utf8_lossy(body);
	let line = text
		.lines()
		.map(str::trim)
		.find(|line| !line.is_empty())
		.unwrap_or_default();
	line.chars().take(ROW).collect()
}

/// Why a body that came back is not a reading, with what it said instead.
fn unreadable(why: &str, body: &[u8]) -> String {
	format!(
		"the vision model answered with something this does not read ({why}): {}",
		first_line(body)
	)
}

#[cfg(test)]
mod tests {
	use super::*;

	use crate::loop_v1::base64::encode;
	use crate::loop_v1::tools::http::standin;

	/// The first bytes of a PNG of `width` by `height`, which is where its size is kept.
	fn png(width: u32, height: u32) -> Vec<u8> {
		let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
		bytes.extend_from_slice(&13u32.to_be_bytes());
		bytes.extend_from_slice(b"IHDR");
		bytes.extend_from_slice(&width.to_be_bytes());
		bytes.extend_from_slice(&height.to_be_bytes());
		bytes
	}

	fn picture() -> ClipboardImage {
		ClipboardImage::from_bytes(png(2, 3)).unwrap()
	}

	#[tokio::test]
	async fn a_reading_is_one_post_and_its_text_and_counts_come_out_of_the_answer() {
		let answer = r#"{"choices":[{"message":{"role":"assistant","content":"A grey connector on a green board."}}],"usage":{"prompt_tokens":1200,"completion_tokens":34}}"#;
		let (base, seen) = standin::serve(vec![standin::route(
			"/v1/chat/completions",
			200,
			"application/json",
			answer,
		)]);
		let reading = ask(
			&format!("{base}/v1"),
			"served-vision",
			&picture(),
			Some(" what is on this board? "),
		)
		.await
		.unwrap_or_else(|error| panic!("{error}"));
		assert_eq!(reading.text, "A grey connector on a green board.");
		assert_eq!(reading.prompt_tokens, 1200);
		assert_eq!(reading.completion_tokens, 34);
		let requests = seen
			.lock()
			.unwrap_or_else(|error| error.into_inner())
			.clone();
		assert_eq!(requests.len(), 1, "{requests:?}");
		let sent = &requests[0];
		assert!(
			sent.starts_with("POST /v1/chat/completions HTTP/1.1 | "),
			"{sent}"
		);
		// The model id is the one the server said it serves, the picture goes as a data URL of
		// its own kind, and the question rides beside it.
		assert!(sent.contains(r#""model":"served-vision""#), "{sent}");
		assert!(
			sent.contains(&format!("data:image/png;base64,{}", encode(&png(2, 3)))),
			"{sent}"
		);
		assert!(
			sent.contains(r#""text":"what is on this board?""#),
			"{sent}"
		);
		assert!(sent.contains(r#""temperature":0"#), "{sent}");
		assert!(sent.contains(r#""max_tokens":300"#), "{sent}");
	}

	#[tokio::test]
	async fn the_question_is_trimmed_and_one_is_asked_when_none_is_given() {
		let (base, seen) = standin::serve(vec![standin::route(
			"/v1/chat/completions",
			200,
			"application/json",
			r#"{"choices":[{"message":{"content":"a desk"}}],"usage":{"prompt_tokens":1,"completion_tokens":1}}"#,
		)]);
		let base = format!("{base}/v1");
		ask(&base, "default", &picture(), None).await.unwrap();
		ask(&base, "default", &picture(), Some("   "))
			.await
			.unwrap();
		ask(
			&base,
			"default",
			&picture(),
			Some("  what is on this board?  "),
		)
		.await
		.unwrap();
		let requests = seen
			.lock()
			.unwrap_or_else(|error| error.into_inner())
			.clone();
		assert_eq!(requests.len(), 3, "{requests:?}");
		// No question, and one of nothing but spaces, is the plain one.
		for sent in &requests[..2] {
			assert!(
				sent.contains(&format!(
					r#""text":"{}""#,
					"What is in this picture? Answer in a few short sentences."
				)),
				"{sent}"
			);
		}
		// A question with spaces around it goes as it is inside them.
		assert!(
			requests[2].contains(r#""text":"what is on this board?""#),
			"{}",
			requests[2]
		);
	}

	#[tokio::test]
	async fn a_server_that_refuses_is_said_with_its_status_and_its_first_line() {
		let (base, _) = standin::serve(vec![standin::route(
			"/v1/chat/completions",
			500,
			"text/plain",
			"the model would not load\nsecond line\n",
		)]);
		let error = ask(&format!("{base}/v1"), "default", &picture(), None)
			.await
			.err()
			.unwrap_or_default();
		assert!(error.contains("the vision model answered 500"), "{error}");
		assert!(error.contains("the model would not load"), "{error}");
		assert!(!error.contains("second line"), "{error}");
	}

	#[tokio::test]
	async fn a_body_that_is_not_the_answer_expected_is_said() {
		let picture = picture();
		// Not JSON at all: what it said instead is named.
		let (base, _) = standin::serve(vec![standin::route(
			"/v1/chat/completions",
			200,
			"text/plain",
			"not a reading at all",
		)]);
		let error = ask(&format!("{base}/v1"), "default", &picture, None)
			.await
			.err()
			.unwrap_or_default();
		assert!(error.contains("something this does not read"), "{error}");
		assert!(error.contains("not a reading at all"), "{error}");

		// JSON, but with no reading and no counts in it.
		for body in [
			r#"{"choices":[]}"#,
			r#"{"choices":[{"message":{"content":"a desk"}}]}"#,
			r#"{"choices":[{"message":{"content":"a desk"}}],"usage":{"prompt_tokens":1}}"#,
		] {
			let (base, _) = standin::serve(vec![standin::route(
				"/v1/chat/completions",
				200,
				"application/json",
				body,
			)]);
			let error = ask(&format!("{base}/v1"), "default", &picture, None)
				.await
				.err()
				.unwrap_or_default();
			assert!(
				error.contains("something this does not read"),
				"{body} said: {error}"
			);
		}
	}

	#[tokio::test]
	async fn a_reading_of_nothing_but_spaces_is_refused_in_a_plain_sentence() {
		let (base, _) = standin::serve(vec![standin::route(
			"/v1/chat/completions",
			200,
			"application/json",
			r#"{"choices":[{"message":{"content":"   \n\t"}}],"usage":{"prompt_tokens":9,"completion_tokens":2}}"#,
		)]);
		let error = ask(&format!("{base}/v1"), "default", &picture(), None)
			.await
			.err()
			.unwrap_or_default();
		assert_eq!(error, "the vision model said nothing of the picture");
	}

	#[tokio::test]
	async fn a_server_that_cannot_be_reached_is_said() {
		// Port 0: no socket can listen on it. A port bound for its number and let go would be
		// lent, and in a parallel run another test's server can have taken it by the time this
		// one connects.
		let error = ask("http://127.0.0.1:0/v1", "default", &picture(), None)
			.await
			.err()
			.unwrap_or_default();
		assert!(error.contains("could not be asked"), "{error}");
	}
}
