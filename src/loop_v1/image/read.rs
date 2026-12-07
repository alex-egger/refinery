//! `image_read`: what is in a picture of the workspace, said by a model that sees.
//!
//! The picture is read the way `/paste` reads one for the loop, through
//! `ClipboardImage::from_bytes` (a PNG, a JPEG, a WebP or a GIF, 12 MiB at most), so what is
//! refused is refused by its bytes, not by its name. With a provider key the picture goes to
//! the session's model in one call, and the answer is what the model says it sees, under the
//! word that a model's reading can be wrong, with the file's path and size and what the call
//! spent. With no provider, the picture goes to the small vision model beside the model on
//! this machine ([`crate::loop_v1::vision`]), whose reading is said the same way; where no
//! vision model is installed, the tool says so, and what puts one here.
//!
//! One concern a file, under this one: `provider`, the one call of the session's model with
//! the picture; the tool, and the local answer, are here.

use std::path::Path;

use rig::tool::{Tool, ToolContext, ToolExecutionError};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::loop_v1::clipboard::ClipboardImage;
use crate::loop_v1::models;
use crate::loop_v1::tools::workspace::{display_relative, resolve_workspace_path};
use crate::loop_v1::vision;

mod provider;

pub(crate) use provider::configure;
use provider::{Session, asked_of_provider, session};

/// The most a picture may weigh, the same bound `/paste` keeps.
const MAX_IMAGE_BYTES: u64 = 12 * 1024 * 1024;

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
		"What is in an image file of the workspace: a photo, a screenshot, a scan, a diagram. On a provider it makes one call of the session's model with the picture and the question, and a call is spent; its answer is what the model says it sees, which can be wrong. With the model on this machine a small vision model beside it reads the picture, and where none is installed the tool says so."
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
		None => local_read(&picture, args.question.as_deref(), &file, bytes).await,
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

/// The local answer: what the small vision model beside the model on this machine says of the
/// picture, under the word that it is a model's reading; where none is installed, the way to
/// put one here. Nothing is asked of a provider, and nothing leaves this machine.
async fn local_read(
	picture: &ClipboardImage,
	question: Option<&str>,
	file: &str,
	bytes: u64,
) -> Result<String, ToolExecutionError> {
	if !models::vision_here() {
		return Ok(format!(
			"image_read: {file} · {} · {}\nThe model on this machine has no vision model beside \
			 it; /models install lfm2.5-vl-450m puts one here (902 MB, once), and nothing was \
			 asked of a provider.\n",
			picture.describe(),
			weighed_up(bytes),
		));
	}
	let reading = vision::read(picture, question)
		.await
		.map_err(ToolExecutionError::other)?;
	Ok(format!(
		"image_read: {file} · {} · {} · asked {} on this machine · {} tokens in and {} out\n\
		 This is a model's reading of the picture, and a model can be wrong, a small one more \
		 than most.\n{}\n",
		picture.describe(),
		weighed_up(bytes),
		models::by(models::Kind::Vision).id,
		reading.prompt_tokens,
		reading.completion_tokens,
		reading.text,
	))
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

	use super::provider::Shape;
	use super::*;
	use crate::loop_v1::dotenv::Env;
	use crate::loop_v1::tools::{
		http::standin,
		workspace::{SwarmTaskContext, with_task_workspace},
	};

	pub(super) const FAKE_KEY: &str = "FAKEVISIONKEY0123456789";
	pub(super) const MODEL: &str = "provider-model";

	/// A workspace of this test's own, removed when it ends.
	struct Scratch(PathBuf);

	impl Scratch {
		fn new(tag: &str) -> Self {
			let path = std::env::temp_dir()
				.join(format!("refinery-image-read-{tag}-{}", std::process::id()));
			let _ = std::fs::remove_dir_all(&path);
			std::fs::create_dir_all(&path).unwrap();
			// The system's own path for it, without Windows' verbatim prefix: a workspace is
			// compared canonicalized.
			Self(crate::loop_v1::paths::canonicalize(&path).unwrap())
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
	pub(super) fn chat_session(base_url: &str) -> Session {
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
			"The model on this machine has no vision model beside it; /models install \
			 lfm2.5-vl-450m puts one here (902 MB, once), and nothing was asked of a provider."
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
