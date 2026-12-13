//! The vision model on this machine, and what it says of a picture.
//!
//! [`refinery_models::models`] puts a small LFM2.5-VL on this machine, fetching it the first time a
//! picture is read, and [`refinery_models::local`] serves it the way it serves the chat model: mistral.rs
//! on the port above the chat model's, started the first time a picture is read, found as it is
//! where one answers there already, and stopped with the session. It is a small model, and what it
//! says of a picture can be wrong, a small one more than most; wherever its reading is passed on,
//! that word goes with it.

use std::time::Duration;

use rig::message::{DocumentSourceKind, MimeType, UserContent};
use serde_json::{Value, json};
use tokio::sync::Mutex;

use refinery_base::Error;
use refinery_models::local::{LocalServer, vision_base_url};
use refinery_models::models;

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

/// Ask the vision model on this machine what is in `picture`, a picture as a prompt carries it:
/// `question` when there is one, and otherwise what is in the picture. The model is fetched if it
/// is not here yet, the way the model that draws is fetched on the first draw. The server is
/// started the first time, and kept for the session.
pub(crate) fn read<'a>(
	picture: &'a UserContent,
	question: Option<&'a str>,
) -> refinery_base::BoxedFuture<'a, Result<Reading, Error>> {
	std::boxed::Box::pin(read_chain(picture, question))
}

async fn read_chain(picture: &UserContent, question: Option<&str>) -> Result<Reading, Error> {
	let mut serving = SERVER.lock().await;
	if serving.is_none() {
		// The first picture read brings the vision model here. Nothing is fetched where a server
		// is already answering with a model of its own, or where the engine has no build for this
		// platform: there would be nothing to read the picture with.
		if !models::vision_here()
			&& !refinery_models::local::answering_at(&vision_base_url()).await
		{
			if !refinery_models::local::engine_buildable() {
				return Err(no_engine().into());
			}
			models::fetch_vision(crate::note).await?;
		}
		let dir = models::vision_dir()?;
		*serving = Some(LocalServer::start_vision(&dir).await?);
	}
	let Some(server) = serving.as_ref() else {
		return Err(
			"the vision model did not start, so there is nothing to read the picture with. Run \
			 `/models` to see what this machine can run, and install the vision model first."
				.into(),
		);
	};
	ask(&vision_base_url(), server.serving(), picture, question).await
}

/// Why no picture can be read on this machine: the engine that would read it has no build here.
fn no_engine() -> String {
	let place = refinery_models::local::engine_path().map_or_else(
		|| "its place under the cache".to_string(),
		|path| path.display().to_string(),
	);
	format!(
		"mistral.rs has no build for this platform, so nothing here can read a picture. Put a `{}` binary at {place} yourself, or answer through an API key. {}",
		refinery_models::local::BINARY,
		refinery_base::dotenv::key_lookup_message()
	)
}

/// Stop the server this session started. One that was already running is left as it was. A
/// reading still going on is waited for, so the engine is not stopped under it.
pub fn stop() -> refinery_base::BoxedFuture<'static, ()> {
	std::boxed::Box::pin(stop_chain())
}

async fn stop_chain() {
	*SERVER.lock().await = None;
}

/// The same for a session ending without a moment to wait in: the server is let go where nothing
/// is being read, and left where something is.
pub fn let_go() {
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
	picture: &UserContent,
	question: Option<&str>,
) -> Result<Reading, Error> {
	let asked = question
		.map(str::trim)
		.filter(|asked| !asked.is_empty())
		.unwrap_or(PLAIN_QUESTION);
	let (data, mime) = encoded(picture)?;
	let request = json!({"model": serving, "messages": [{"role": "user", "content": [
		{"type": "image_url", "image_url": {"url": format!("data:{mime};base64,{data}")}},
		{"type": "text", "text": asked},
	]}], "max_tokens": MAX_TOKENS, "temperature": 0});
	refinery_base::install_tls_provider();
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
		return Err(
			format!("the vision model answered {status}: {}", first_line(&body)).into(),
		);
	}
	said(&body)
}

/// What a model's answer carries, read out of the one shape this engine writes it in.
fn said(body: &[u8]) -> Result<Reading, Error> {
	let found: Value =
		serde_json::from_slice(body).map_err(|error| unreadable(&error.to_string(), body))?;
	let text = found["choices"][0]["message"]["content"]
		.as_str()
		.map(str::trim)
		.ok_or_else(|| unreadable("no reading in it", body))?
		.to_string();
	if text.is_empty() {
		return Err("the vision model said nothing of the picture".into());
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
fn encoded(picture: &UserContent) -> Result<(String, &'static str), Error> {
	let UserContent::Image(part) = picture else {
		return Err("the picture could not be shaped for the vision model".into());
	};
	let DocumentSourceKind::Base64(data) = &part.data else {
		return Err("the picture could not be encoded for the vision model".into());
	};
	let mime = part
		.media_type
		.clone()
		.map(|kind| kind.to_mime_type())
		.unwrap_or("application/octet-stream");
	Ok((data.clone(), mime))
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

/// The first line a body holds, cut to a screen row, the way `crate::local` says an engine's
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
mod tests;
