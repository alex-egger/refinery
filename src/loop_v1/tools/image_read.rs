//! `image_read`: what is in a picture of the workspace, said by a model that sees.
//!
//! The picture is read the way `/paste` reads one for the loop, through
//! `ClipboardImage::from_bytes` (a PNG, a JPEG, a WebP or a GIF, 12 MiB at most), so what is
//! refused is refused by its bytes, not by its name. With a provider key the picture goes to
//! the session's model in one call, and the answer is what the model says it sees, under the
//! word that a model's reading can be wrong, with the file's path and size and what the call
//! spent. With no provider, the model on this machine sees no pictures yet and the tool says
//! so in one sentence. That second engine waits for the user's go for a download of about a
//! gigabyte: [`local_read`] is the seam where it will be asked.

use std::{path::Path, sync::Arc};

use rig::message::{DocumentSourceKind, MimeType, UserContent};
use rig::tool::{Tool, ToolContext, ToolExecutionError};
use serde::Deserialize;
use serde_json::{Value, json};
use url::Url;

use super::http;
use crate::loop_v1::{
	clipboard::ClipboardImage,
	dotenv::{Env, Provider},
	memory::now,
	tools::workspace::{display_relative, resolve_workspace_path},
};

/// The most a picture may weigh, the same bound `/paste` keeps.
const MAX_IMAGE_BYTES: u64 = 12 * 1024 * 1024;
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
	shape: Shape,
	/// The address the API's paths hang from. Empty means the provider's own.
	base_url: String,
	api_key: String,
	/// The session's model, as its configuration names it.
	model: String,
}

/// The shape of the API a model is asked on. The loop sends the same picture through rig,
/// which shapes it per provider; this one call is made directly, so the shapes are built here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shape {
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
fn session() -> Option<Arc<Session>> {
	SESSION
		.read()
		.unwrap_or_else(|error| error.into_inner())
		.clone()
}

#[derive(Debug, Clone, Deserialize)]
pub struct ImageReadArgs {
	/// An image in the workspace: a PNG, a JPEG, a WebP or a GIF, 12 MiB at most.
	pub file: String,
	/// What to look at, when the question is a narrow one.
	#[serde(default)]
	pub question: Option<String>,
}

pub struct ImageRead;

impl Tool for ImageRead {
	const NAME: &'static str = "image_read";
	type Error = ToolExecutionError;
	type Args = ImageReadArgs;
	type Output = String;

	fn description(&self) -> String {
		"What is in an image file of the workspace: a photo, a screenshot, a scan, a diagram. On a provider it makes one call of the session's model with the picture and the question, and a call is spent; its answer is what the model says it sees, which can be wrong. With the model on this machine there is no vision model yet, and the tool says so."
			.to_string()
	}

	fn parameters(&self) -> Value {
		json!({"type":"object","required":["file"],"properties":{
			"file":{"type":"string","description":"An image in the workspace"},
			"question":{"type":"string","description":"What to look at, when the question is a narrow one"}
		}})
	}

	async fn call(
		&self,
		_ctx: &mut ToolContext,
		args: Self::Args,
	) -> Result<String, Self::Error> {
		image_read_in(&args, session().as_deref()).await
	}
}

/// The tool's answer, for the picture at `args.file`.
pub(crate) async fn image_read_in(
	args: &ImageReadArgs,
	session: Option<&Session>,
) -> Result<String, ToolExecutionError> {
	let path = resolve_workspace_path(&args.file)?;
	if !path.is_file() {
		return Err(ToolExecutionError::other(format!(
			"'{}' is not a file",
			display_relative(&path)
		)));
	}
	let file = display_relative(&path);
	let bytes = weighed(&path, &file)?;
	// A file that grew between the weigh and the read is caught again by `from_bytes`.
	let picture = ClipboardImage::from_bytes(std::fs::read(&path).map_err(|error| {
		ToolExecutionError::other(format!("{file} could not be read: {error}"))
	})?)
	.map_err(|why| not_a_picture(&file, why))?;
	match session {
		Some(session) => {
			asked_of_provider(session, &args.question, &picture, &file, bytes).await
		}
		None => Ok(local_read(&picture, &file, bytes)),
	}
}

/// The file's weight, refused when it is more than a picture may weigh. Weighed before it is
/// read, so an oversized file is never read at all.
fn weighed(path: &Path, file: &str) -> Result<u64, ToolExecutionError> {
	let bytes = path
		.metadata()
		.map_err(|error| {
			ToolExecutionError::other(format!("{file} could not be weighed: {error}"))
		})?
		.len();
	if bytes > MAX_IMAGE_BYTES {
		return Err(ToolExecutionError::other(format!(
			"{file} is {:.1} MB, more than the 12 MB a picture may weigh here",
			bytes as f64 / (1024.0 * 1024.0)
		)));
	}
	Ok(bytes)
}

/// Why the bytes are no picture, in this tool's own words. The clipboard's sentence speaks of
/// a clipboard, and this picture came from a file.
fn not_a_picture(file: &str, why: String) -> ToolExecutionError {
	if why.contains("empty") {
		return ToolExecutionError::other(format!("{file} has nothing in it"));
	}
	if why.contains("more than the 12 MB") {
		return ToolExecutionError::other(why);
	}
	ToolExecutionError::other(format!(
		"{file} is not a picture this reads: a PNG, a JPEG, a WebP or a GIF, told by its \
		 bytes, not by its name"
	))
}

// ---------------------------------------------------------------------------------------
// The local model
// ---------------------------------------------------------------------------------------

/// Where the model on this machine will be asked, once an engine serves a vision model here:
/// mistral.rs serves one on a second port, started on first use and downloaded once with a
/// pinned checksum, as the text model is. The download, about 1 GB, waits for the user's go,
/// so until then this answers in one sentence and nothing is asked of an engine or a wire.
fn local_read(picture: &ClipboardImage, file: &str, bytes: u64) -> String {
	format!(
		"image_read: {file} · {} · {}\nThe model on this machine cannot see pictures yet; a key \
		 whose model can see would read this one, and nothing was asked of a provider.\n",
		picture.describe(),
		weighed_up(bytes),
	)
}

// ---------------------------------------------------------------------------------------
// The provider
// ---------------------------------------------------------------------------------------

/// One call of the session's model with the question and the picture, and what comes back
/// under the word that it is a model's reading.
async fn asked_of_provider(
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

/// A weight as a person reads it: bytes under a kibibyte, kilobytes under a mebibyte,
/// megabytes beyond.
fn weighed_up(bytes: u64) -> String {
	if bytes < 1024 {
		format!("{bytes} B")
	} else if bytes < 1024 * 1024 {
		format!("{} KB", bytes / 1024)
	} else {
		format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
	}
}

#[cfg(test)]
mod tests {
	use std::path::{Path, PathBuf};

	use super::*;
	use crate::loop_v1::tools::{
		http::standin,
		workspace::{SwarmTaskContext, with_task_workspace},
	};

	const FAKE_KEY: &str = "FAKEVISIONKEY0123456789";
	const MODEL: &str = "provider-model";

	/// A workspace of this test's own, removed when it ends.
	struct Scratch(PathBuf);

	impl Scratch {
		fn new(tag: &str) -> Self {
			let path = std::env::temp_dir()
				.join(format!("refinery-image-read-{tag}-{}", std::process::id()));
			let _ = std::fs::remove_dir_all(&path);
			std::fs::create_dir_all(&path).unwrap();
			// The system's own path for it, since a workspace is compared canonicalized.
			Self(path.canonicalize().unwrap())
		}

		fn path(&self) -> &Path {
			&self.0
		}

		fn write(&self, name: &str, bytes: &[u8]) {
			let path = self.0.join(name);
			std::fs::create_dir_all(path.parent().unwrap()).unwrap();
			std::fs::write(path, bytes).unwrap();
		}
	}

	impl Drop for Scratch {
		fn drop(&mut self) {
			let _ = std::fs::remove_dir_all(&self.0);
		}
	}

	/// The work runs with the scratch directory as its workspace.
	async fn in_workspace<R>(
		scratch: &Scratch,
		work: impl std::future::Future<Output = R>,
	) -> R {
		let mut context = SwarmTaskContext::new_root(1, 4);
		context.root = scratch.path().to_path_buf();
		with_task_workspace(context, work).await
	}

	/// The first bytes of a PNG of `width` by `height`, which is where its size is kept.
	fn png(width: u32, height: u32) -> Vec<u8> {
		let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
		bytes.extend_from_slice(&13u32.to_be_bytes());
		bytes.extend_from_slice(b"IHDR");
		bytes.extend_from_slice(&width.to_be_bytes());
		bytes.extend_from_slice(&height.to_be_bytes());
		bytes
	}

	/// A JPEG cut off before its first frame is whole: its bytes say JPEG, and nothing more.
	fn truncated_jpeg() -> Vec<u8> {
		let mut bytes = b"\xff\xd8\xff\xfe\x00\x04ab".to_vec();
		bytes.extend_from_slice(&[0xFF, 0xC0, 0x00, 0x11, 0x08]);
		bytes.extend_from_slice(&480u16.to_be_bytes());
		bytes.extend_from_slice(&640u16.to_be_bytes());
		bytes
	}

	fn asked(file: &str) -> ImageReadArgs {
		ImageReadArgs {
			file: file.to_string(),
			question: None,
		}
	}

	/// A provider on this machine, with a key that opens nothing real.
	fn chat_session(base_url: &str) -> Session {
		Session {
			shape: Shape::Chat,
			base_url: base_url.to_string(),
			api_key: FAKE_KEY.to_string(),
			model: MODEL.to_string(),
		}
	}

	#[tokio::test]
	async fn a_picture_outside_the_workspace_is_refused() {
		let workspace = Scratch::new("inside");
		let elsewhere = Scratch::new("elsewhere");
		elsewhere.write("picture.png", &png(2, 3));
		let said = in_workspace(&workspace, async {
			image_read_in(
				&asked(&elsewhere.path().join("picture.png").display().to_string()),
				None,
			)
			.await
		})
		.await
		.expect_err("refused")
		.to_string();
		assert!(said.contains("outside workspace"), "{said}");
	}

	#[tokio::test]
	async fn what_is_not_a_picture_is_refused_by_its_bytes_not_by_its_name() {
		let scratch = Scratch::new("not-a-picture");
		scratch.write("board.png", b"plain text, though the name says png");
		scratch.write("cut.png", b"\x89PNG");
		for file in ["board.png", "cut.png"] {
			let said =
				in_workspace(&scratch, async { image_read_in(&asked(file), None).await })
					.await
					.expect_err("refused")
					.to_string();
			assert!(
				said.contains("is not a picture this reads")
					&& said.contains("told by its bytes"),
				"{said}"
			);
		}
	}

	#[tokio::test]
	async fn a_picture_heavier_than_twelve_megabytes_is_refused_unread() {
		let scratch = Scratch::new("too-heavy");
		let big = scratch.path().join("big.png");
		std::fs::File::create(&big)
			.unwrap()
			.set_len(MAX_IMAGE_BYTES + 1)
			.unwrap();
		let said = in_workspace(&scratch, async {
			image_read_in(&asked("big.png"), None).await
		})
		.await
		.expect_err("refused")
		.to_string();
		assert!(said.contains("more than the 12 MB"), "{said}");
	}

	#[tokio::test]
	async fn with_no_provider_the_local_answer_says_so_and_names_the_file() {
		let scratch = Scratch::new("local");
		scratch.write("frame.jpg", &truncated_jpeg());
		let said = in_workspace(&scratch, async {
			image_read_in(&asked("frame.jpg"), None).await
		})
		.await
		.unwrap_or_else(|error| panic!("{error}"));
		let lines: Vec<&str> = said.lines().collect();
		assert_eq!(lines[0], "image_read: frame.jpg · 640×480 jpg · 17 B");
		assert_eq!(
			lines[1],
			"The model on this machine cannot see pictures yet; a key whose model can see \
			 would read this one, and nothing was asked of a provider."
		);
	}

	#[tokio::test]
	async fn on_a_provider_one_call_is_made_and_its_answer_is_the_model_s() {
		let answer = r#"{"choices":[{"message":{"role":"assistant","content":"A grey connector on a green board."}}],"usage":{"prompt_tokens":1200,"completion_tokens":34,"total_tokens":1234,"cost":0.0021}}"#;
		let (base, seen) = standin::serve(vec![standin::route(
			"/v1/chat/completions",
			200,
			"application/json",
			answer,
		)]);
		let scratch = Scratch::new("provider");
		scratch.write("board.png", &png(64, 48));
		let session = chat_session(&format!("{base}/v1"));
		let said = in_workspace(&scratch, async {
			image_read_in(
				&ImageReadArgs {
					file: "board.png".to_string(),
					question: Some(" what is on this board? ".to_string()),
				},
				Some(&session),
			)
			.await
		})
		.await
		.unwrap_or_else(|error| panic!("{error}"));
		let lines: Vec<&str> = said.lines().collect();
		assert!(
			lines[0].starts_with(
				"image_read: board.png · 64×48 png · 24 B · asked provider-model ·"
			),
			"{}",
			lines[0]
		);
		assert_eq!(
			lines[1],
			"This is a model's reading of the picture, and a model can be wrong."
		);
		assert_eq!(lines[2], "A grey connector on a green board.");
		assert_eq!(
			lines[3],
			"one call of provider-model: 1200 tokens in and 34 out, $0.0021 by the service's \
			 own count"
		);
		// One call, with the key in its header and the picture beside the question, and the
		// key nowhere in the answer.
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
		assert!(
			sent.contains(&format!("authorization: Bearer {FAKE_KEY}")),
			"{sent}"
		);
		assert!(
			sent.contains(r#""model":"provider-model""#)
				&& sent.contains("what is on this board?")
				&& sent.contains("data:image/png;base64,"),
			"{sent}"
		);
		assert!(!said.contains(FAKE_KEY), "{said}");
	}

	#[tokio::test]
	async fn a_refusing_service_is_said_without_the_key_in_it() {
		let (base, seen) = standin::serve(vec![standin::route(
			"/v1/chat/completions",
			401,
			"application/json",
			r#"{"error":{"message":"wrong key FAKESK1234567890 for this plan"}}"#,
		)]);
		let scratch = Scratch::new("refused");
		scratch.write("board.png", &png(2, 3));
		let session = chat_session(&format!("{base}/v1"));
		let said = in_workspace(&scratch, async {
			image_read_in(&asked("board.png"), Some(&session)).await
		})
		.await
		.expect_err("refused")
		.to_string();
		assert!(
			said.contains(&format!("the model {MODEL} answered 401")),
			"{said}"
		);
		assert!(!said.contains(FAKE_KEY), "{said}");
		assert_eq!(
			seen.lock().unwrap_or_else(|error| error.into_inner()).len(),
			1
		);
	}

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

	#[test]
	fn a_weight_is_read_as_a_person_reads_it() {
		assert_eq!(weighed_up(13), "13 B");
		assert_eq!(weighed_up(86_016), "84 KB");
		assert_eq!(weighed_up(2_500_000), "2.4 MB");
	}

	/// Live smoke, run by hand with a key whose model can see, and one real picture of the
	/// workspace: `cargo test --locked -- --ignored live_image_read --nocapture`
	#[tokio::test]
	#[ignore = "makes a real paid call of the session's model"]
	async fn live_image_read() {
		let started = std::time::Instant::now();
		configure(&Env::new().expect("a configuration with a key"));
		let said = image_read_in(
			&ImageReadArgs {
				file: "assets/approval.png".to_string(),
				question: Some(
					"What does this screen ask the user, in one sentence?".to_string(),
				),
			},
			session().as_deref(),
		)
		.await
		.unwrap_or_else(|error| format!("(not answered) {error}"));
		eprintln!("--- image_read, {:?}\n{said}", started.elapsed());
	}
}
