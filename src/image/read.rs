//! `image_read`: what is in a picture of the workspace, said by a model that sees.
//!
//! The picture is read the way `/paste` reads one for the loop, through
//! `ClipboardImage::from_bytes` (a PNG, a JPEG, a WebP or a GIF, 12 MiB at most), so what is
//! refused is refused by its bytes, not by its name. With a provider key the picture goes to
//! the session's model in one call, and the answer is what the model says it sees, under the
//! word that a model's reading can be wrong, with the file's path and size and what the call
//! spent. With no provider, the picture goes to the small vision model beside the model on
//! this machine ([`crate::vision`]), whose reading is said the same way; where no
//! vision model is installed, the tool says so, and what puts one here.
//!
//! One concern a file, under this one: `provider`, the one call of the session's model with
//! the picture; the tool, and the local answer, are here.

use refinery_base::tool_impl;
use std::path::Path;

use rig::tool::ToolExecutionError;
use serde::Deserialize;
use serde_json::json;

use crate::clipboard::ClipboardImage;
use crate::models;
use crate::tools::workspace::{display_relative, resolve_workspace_path};
use crate::vision;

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

tool_impl! {
	ImageRead {
		name: "image_read",
		args: ImageReadArgs,
		description: "What is in an image file of the workspace: a photo, a screenshot, a scan, a diagram. On a provider it makes one call of the session's model with the picture and the question, and a call is spent; its answer is what the model says it sees, which can be wrong. With the model on this machine a small vision model beside it reads the picture, and where none is installed the tool says so.",
		parameters: json!({"type":"object","required":["file"],"properties":{
					"file":{"type":"string","description":"An image in the workspace"},
					"question":{"type":"string","description":"What to look at, when the question is a narrow one"}
				}}),
		call: args => image_read_in(&args, session().as_deref()).await,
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
mod tests;
