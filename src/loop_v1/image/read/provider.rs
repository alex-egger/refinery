//! The session's provider: the one call of its model with the question and the picture, built
//! for the shape of the API the session talks to, and what the call spent.

use std::sync::Arc;

use rig::message::{DocumentSourceKind, MimeType, UserContent};
use rig::tool::ToolExecutionError;
use serde_json::{Value, json};
use url::Url;

use super::weighed_up;
use crate::loop_v1::clipboard::ClipboardImage;
use crate::loop_v1::dotenv::{Env, Provider};
use crate::loop_v1::memory::now;
use crate::loop_v1::tools::http;

/// What is asked when the question is not named.
const PLAIN_QUESTION: &str = "What is in this image? Answer in a sentence or two.";
/// What Anthropic's Messages API wants on every request.
const ANTHROPIC_VERSION: &str = "2023-06-01";
/// How much of a reading one Anthropic call may answer with.
const ANTHROPIC_MAX_TOKENS: u64 = 1024;

/// The provider the session talks to, read once from the configuration the way the keys and
/// the image model are. The key is in it, so it has no `Debug` and is never printed.
pub(crate) struct Session {
	/// The shape of the API the model is asked on.
	pub(super) shape: Shape,
	/// The address the API's paths hang from. Empty means the provider's own.
	pub(super) base_url: String,
	pub(super) api_key: String,
	/// The session's model, as its configuration names it.
	pub(super) model: String,
}

/// The shape of the API a model is asked on. The loop sends the same picture through rig,
/// which shapes it per provider; this one call is made directly, so the shapes are built here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Shape {
	/// Chat Completions: OpenAI's own, and every endpoint that speaks its API.
	Chat,
	/// Anthropic's Messages API.
	Messages,
}

static SESSION: std::sync::RwLock<Option<Arc<Session>>> = std::sync::RwLock::new(None);

/// What this session asks pictures of, said once before the first prompt. The model on this
/// machine is none: it sees no pictures yet, and [`local_read`] answers for it.
pub(crate) fn configure(env: &Env) {
	let shape = match env.provider {
		Provider::OpenAi | Provider::Compatible => Some(Shape::Chat),
		Provider::Anthropic => Some(Shape::Messages),
		Provider::Local => None,
	};
	let configured = shape
		.filter(|_| !env.api_key.trim().is_empty())
		.map(|shape| Session {
			shape,
			base_url: env.base_url.clone(),
			api_key: env.api_key.trim().to_string(),
			model: env.model.as_str().to_string(),
		});
	*SESSION.write().unwrap_or_else(|error| error.into_inner()) = configured.map(Arc::new);
}

/// The session's provider, when there is one to ask.
pub(super) fn session() -> Option<Arc<Session>> {
	SESSION
		.read()
		.unwrap_or_else(|error| error.into_inner())
		.clone()
}

/// One call of the session's model with the question and the picture, and what comes back
/// under the word that it is a model's reading.
pub(super) async fn asked_of_provider(
	session: &Session,
	question: &Option<String>,
	picture: &ClipboardImage,
	file: &str,
	bytes: u64,
) -> Result<String, ToolExecutionError> {
	let asked = question
		.as_deref()
		.map(str::trim)
		.filter(|asked| !asked.is_empty())
		.unwrap_or(PLAIN_QUESTION);
	let (data, mime) = encoded(picture)?;
	let (address, headers, body) = request(session, asked, &data, mime);
	// The values are built here, so the call takes them as the slices it reads.
	let carried: Vec<(&str, &str)> = headers
		.iter()
		.map(|(name, value)| (*name, value.as_str()))
		.collect();
	let address = Url::parse(&address).map_err(|error| {
		ToolExecutionError::other(format!("the model's address is wrong: {error}"))
	})?;
	let answer = http::post_json(&address, &body, &carried).await?;
	if !answer.ok() {
		return Err(refused(session, &answer));
	}
	let found: Value = serde_json::from_slice(&answer.body).map_err(|error| {
		ToolExecutionError::other(format!(
			"the model {} answered with something this does not read ({}): {}",
			session.model,
			error,
			session.redact(&http::first_words(&answer.body, 200)),
		))
	})?;
	let said = said(session.shape, &found);
	let mut out = format!(
		"image_read: {file} · {} · {} · asked {} · {}\n",
		picture.describe(),
		weighed_up(bytes),
		session.model,
		now(),
	);
	out.push_str("This is a model's reading of the picture, and a model can be wrong.\n");
	out.push_str(said.text.trim());
	out.push('\n');
	out.push_str(&spent(session, said.usage));
	Ok(out)
}

/// The picture as the loop sends it: base64 of its bytes, and its kind as a MIME string.
fn encoded(picture: &ClipboardImage) -> Result<(String, &'static str), ToolExecutionError> {
	let UserContent::Image(part) = picture.to_content() else {
		return Err(ToolExecutionError::other(
			"the picture could not be shaped for a model",
		));
	};
	let DocumentSourceKind::Base64(data) = part.data else {
		return Err(ToolExecutionError::other(
			"the picture could not be encoded for a model",
		));
	};
	let mime = part
		.media_type
		.map(|kind| kind.to_mime_type())
		.unwrap_or("application/octet-stream");
	Ok((data, mime))
}

/// The request: its address, the headers its key rides in, and its body, built the way
/// `model_message` (`agent/turn.rs`) builds a picture for the loop — the question as the text,
/// then the image. The key rides in a header, never in the address and never in the answer.
fn request(
	session: &Session,
	question: &str,
	data: &str,
	mime: &str,
) -> (String, Vec<(&'static str, String)>, Value) {
	match session.shape {
		Shape::Chat => (
			format!("{}/chat/completions", base(session)),
			vec![("authorization", format!("Bearer {}", session.api_key))],
			json!({"model": session.model, "messages": [{"role": "user", "content": [
				{"type": "text", "text": question},
				{"type": "image_url", "image_url":
					{"url": format!("data:{mime};base64,{data}")}},
			]}]}),
		),
		Shape::Messages => (
			format!("{}/v1/messages", base(session)),
			vec![
				("x-api-key", session.api_key.clone()),
				("anthropic-version", ANTHROPIC_VERSION.to_string()),
			],
			json!({"model": session.model, "max_tokens": ANTHROPIC_MAX_TOKENS, "messages": [
				{"role": "user", "content": [
					{"type": "text", "text": question},
					{"type": "image", "source":
						{"type": "base64", "media_type": mime, "data": data}},
				]},
			]}),
		),
	}
}

/// The address the API's paths hang from: the configuration's, or the provider's own.
fn base(session: &Session) -> String {
	if session.base_url.trim().is_empty() {
		return match session.shape {
			Shape::Chat => "https://api.openai.com/v1".to_string(),
			Shape::Messages => "https://api.anthropic.com".to_string(),
		};
	}
	session.base_url.trim().trim_end_matches('/').to_string()
}

/// Why the service would not answer: its status and its own words, with the key out.
fn refused(session: &Session, answer: &http::Answer) -> ToolExecutionError {
	ToolExecutionError::other(format!(
		"the model {} answered {}: {}",
		session.model,
		answer.status,
		session.redact(&http::first_words(&answer.body, 200)),
	))
}

/// What a model's answer carries: what it said, and what the call counted.
struct Said {
	text: String,
	usage: Option<Usage>,
}

struct Usage {
	tokens_in: u64,
	tokens_out: u64,
	/// What the service itself priced the call at, when it priced it.
	dollars: Option<f64>,
}

/// A model's answer, whichever API wrote it. A reading split over parts is joined; parts that
/// carry no text are left out.
fn said(shape: Shape, found: &Value) -> Said {
	let text = |value: &Value| value.as_str().map(str::to_string);
	let usage = |into: &str, outof: &str| {
		let counted = &found["usage"];
		Some(Usage {
			tokens_in: counted[into].as_u64()?,
			tokens_out: counted[outof].as_u64()?,
			dollars: match shape {
				Shape::Chat => counted["cost"].as_f64(),
				Shape::Messages => None,
			},
		})
	};
	match shape {
		Shape::Chat => Said {
			text: found["choices"][0]["message"]["content"]
				.as_str()
				.unwrap_or_default()
				.to_string(),
			usage: usage("prompt_tokens", "completion_tokens"),
		},
		Shape::Messages => Said {
			text: found["content"]
				.as_array()
				.map(|parts| {
					parts
						.iter()
						.filter_map(|part| text(&part["text"]))
						.collect::<Vec<_>>()
						.join("\n")
				})
				.unwrap_or_default(),
			usage: usage("input_tokens", "output_tokens"),
		},
	}
}

/// What the call spent, as the answer counts it: its tokens, and the price when the service
/// said one. With no count, the price is the provider's for the model, and is said to be.
fn spent(session: &Session, usage: Option<Usage>) -> String {
	let Some(usage) = usage else {
		return format!(
			"one call of {}: the service sent no count of tokens, and what it costs is the \
			 provider's price for the model",
			session.model,
		);
	};
	let priced = usage
		.dollars
		.map(|dollars| format!("${dollars:.4} by the service's own count"))
		.unwrap_or_else(|| "at the provider's price for the model".to_string());
	format!(
		"one call of {}: {} tokens in and {} out, {priced}",
		session.model, usage.tokens_in, usage.tokens_out,
	)
}

impl Session {
	/// `text` with this session's own key taken out: a service that refuses a request
	/// sometimes says the key back.
	fn redact(&self, text: &str) -> String {
		text.replace(&self.api_key, "[key]")
	}
}
#[cfg(test)]
mod tests {
	use super::super::tests::{FAKE_KEY, chat_session};
	use super::*;
	use crate::loop_v1::dotenv::Env;

	#[test]
	fn the_two_apis_get_the_shapes_they_ask_for() {
		let chat = chat_session("");
		let (address, headers, body) =
			request(&chat, "what is this?", "QkVBUkM=", "image/png");
		assert_eq!(address, "https://api.openai.com/v1/chat/completions");
		assert_eq!(
			headers,
			vec![("authorization", format!("Bearer {FAKE_KEY}"))]
		);
		assert_eq!(
			body["messages"][0]["content"][0],
			json!({"type": "text", "text": "what is this?"})
		);
		assert_eq!(
			body["messages"][0]["content"][1],
			json!({"type": "image_url", "image_url":
				{"url": "data:image/png;base64,QkVBUkM="}})
		);

		let anthropic = Session {
			shape: Shape::Messages,
			base_url: "https://proxy.example/anthropic/".to_string(),
			api_key: FAKE_KEY.to_string(),
			model: "claude-haiku-4-5".to_string(),
		};
		let (address, headers, body) =
			request(&anthropic, "what is this?", "QkVBUkM=", "image/jpeg");
		assert_eq!(address, "https://proxy.example/anthropic/v1/messages");
		assert_eq!(
			headers,
			vec![
				("x-api-key", FAKE_KEY.to_string()),
				("anthropic-version", "2023-06-01".to_string()),
			]
		);
		assert_eq!(body["max_tokens"], 1024);
		assert_eq!(
			body["messages"][0]["content"][1],
			json!({"type": "image", "source": {
				"type": "base64", "media_type": "image/jpeg", "data": "QkVBUkM="}})
		);
	}

	#[test]
	fn an_answer_is_read_as_either_api_writes_it_and_its_spend_with_it() {
		let chat = said(
			Shape::Chat,
			&serde_json::from_str::<Value>(
				r#"{"choices":[{"message":{"content":"a teapot"}}],"usage":{"prompt_tokens":10,"completion_tokens":4,"total_tokens":14}}"#,
			)
			.unwrap(),
		);
		assert_eq!(chat.text, "a teapot");
		assert_eq!(
			spent(&chat_session(""), chat.usage),
			"one call of provider-model: 10 tokens in and 4 out, at the provider's price for \
			 the model"
		);
		let messages = said(
			Shape::Messages,
			&serde_json::from_str::<Value>(
				r#"{"content":[{"type":"text","text":"a teapot"},{"type":"text","text":"with a lid"}],"usage":{"input_tokens":12,"output_tokens":5}}"#,
			)
			.unwrap(),
		);
		assert_eq!(messages.text, "a teapot\nwith a lid");
		assert_eq!(
			spent(&chat_session(""), messages.usage),
			"one call of provider-model: 12 tokens in and 5 out, at the provider's price for \
			 the model"
		);
		// A model that says nothing and no count with it are said, not guessed.
		let empty = said(
			Shape::Chat,
			&serde_json::from_str::<Value>(r#"{"choices":[{"message":{"content":null}}]}"#)
				.unwrap(),
		);
		assert_eq!(empty.text, "");
		assert!(empty.usage.is_none());
		assert_eq!(
			spent(&chat_session(""), empty.usage),
			"one call of provider-model: the service sent no count of tokens, and what it \
			 costs is the provider's price for the model"
		);
	}

	#[test]
	fn the_session_is_whatever_the_configuration_says_to_ask() {
		let openai = Env::from_toml_str(r#"personal = "sk-ok""#).unwrap();
		configure(&openai);
		let asked = session().unwrap();
		assert_eq!(asked.model, crate::loop_v1::model::OPENAI_DEFAULT_MODEL);
		assert_eq!(asked.shape, Shape::Chat);
		assert_eq!(asked.base_url, "");

		let local = Env::from_toml_str("provider = \"local\"").unwrap();
		configure(&local);
		assert!(session().is_none(), "the local model is asked at the seam");
	}
}
