//! `image_gen`: an image drawn into the workspace, on this machine or on the provider's image
//! model.

use std::path::{Path, PathBuf};

use rig::tool::{Tool, ToolContext, ToolExecutionError};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::loop_v1::{
	image::{self, Drawing, Engine, Plan},
	tools::workspace::{display_relative, resolve_workspace_path},
};

/// What a file name made from the prompt keeps of it: this many words, this many letters.
const NAME_WORDS: usize = 6;
const NAME_CHARS: usize = 40;

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct ImageGenArgs {
	/// What to draw.
	pub prompt: String,
	/// Where the PNG goes, under the workspace. Default: `images/<prompt>.png`.
	#[serde(default)]
	pub path: Option<String>,
	/// `local` or `cloud`.
	#[serde(default)]
	pub engine: Option<String>,
	/// `square`, `landscape` or `portrait`.
	#[serde(default)]
	pub aspect: Option<String>,
}

pub(crate) struct ImageGen;

impl Tool for ImageGen {
	const NAME: &'static str = "image_gen";
	type Error = ToolExecutionError;
	type Args = ImageGenArgs;
	type Output = String;

	fn description(&self) -> String {
		"Draw an image into the workspace as a PNG and give its path. You do not see the result, \
		 so say what you asked for, not what it shows. `engine` \"local\" is SD-Turbo on this \
		 machine: free, private, 512 px, about fifteen seconds. \"cloud\" is the provider's image \
		 model: sharper, about one US cent. Default: cloud where the provider has one, else \
		 local."
			.to_string()
	}

	fn parameters(&self) -> Value {
		json!({"type":"object","required":["prompt"],"properties":{
			"prompt":{"type":"string","description":"What to draw, as a short caption"},
			"path":{"type":"string","description":"PNG path under the workspace. Default images/<prompt>.png"},
			"engine":{"type":"string","enum":["local","cloud"],"description":"local: SD-Turbo on this machine. cloud: the provider's image model"},
			"aspect":{"type":"string","enum":["square","landscape","portrait"],"description":"Default square"}
		}})
	}

	async fn call(
		&self,
		_ctx: &mut ToolContext,
		args: Self::Args,
	) -> Result<String, Self::Error> {
		draw(args).await
	}
}

async fn draw(args: ImageGenArgs) -> Result<String, ToolExecutionError> {
	let prompt = args.prompt.trim();
	if prompt.is_empty() {
		return Err(ToolExecutionError::other("prompt cannot be empty"));
	}
	let plan = image::plan(
		args.engine.as_deref().unwrap_or_default(),
		args.aspect.as_deref().unwrap_or_default(),
	)
	.map_err(ToolExecutionError::other)?;
	let (dest, path) = target(args.path.as_deref(), prompt)?;
	let drawn = image::draw(&plan, prompt)
		.await
		.map_err(ToolExecutionError::other)?;
	write(&dest, &drawn.png)?;
	Ok(report(&path, &plan, &drawn))
}

/// `images/<prompt>.png`: the prompt's first words, as a file name.
pub(crate) fn default_path(prompt: &str) -> String {
	let mut name = String::new();
	for word in prompt
		.split(|c: char| !c.is_ascii_alphanumeric())
		.filter(|word| !word.is_empty())
		.map(str::to_ascii_lowercase)
		.take(NAME_WORDS)
	{
		if !name.is_empty() {
			name.push('-');
		}
		name.push_str(&word);
	}
	if name.chars().count() > NAME_CHARS {
		let cut: String = name.chars().take(NAME_CHARS).collect();
		name = match cut.rfind('-') {
			Some(at) if at > 0 => cut[..at].to_string(),
			_ => cut,
		};
	}
	if name.is_empty() {
		name = "image".to_string();
	}
	format!("images/{name}.png")
}

/// Where the image is written, and the same as the user sees it. A file already there is left
/// alone: the next free name beside it is taken.
fn target(asked: Option<&str>, prompt: &str) -> Result<(PathBuf, String), ToolExecutionError> {
	let wanted = match asked.map(str::trim).filter(|path| !path.is_empty()) {
		Some(raw) => resolve_workspace_path(raw)?,
		None => crate::loop_v1::tools::workspace::workspace_root().join(default_path(prompt)),
	};
	let dest = free_name(wanted.with_extension("png"))?;
	Ok((dest.clone(), display_relative(&dest)))
}

/// `name.png`, or `name-2.png`, `name-3.png`… where the one before it is taken.
fn free_name(wanted: PathBuf) -> Result<PathBuf, ToolExecutionError> {
	let stem = wanted
		.file_stem()
		.unwrap_or_default()
		.to_string_lossy()
		.into_owned();
	for taken in 1..=99_u32 {
		let candidate = if taken == 1 {
			wanted.clone()
		} else {
			wanted.with_file_name(format!("{stem}-{taken}.png"))
		};
		if !candidate.exists() {
			return Ok(candidate);
		}
	}
	Err(ToolExecutionError::other(format!(
		"there are already 98 files named {stem} here; name the image something else"
	)))
}

/// The image written whole or not at all: to a file beside its place, then moved onto it.
fn write(dest: &Path, png: &[u8]) -> Result<(), ToolExecutionError> {
	if let Some(parent) = dest.parent() {
		std::fs::create_dir_all(parent).map_err(|e| {
			ToolExecutionError::other(format!("could not create {}: {e}", parent.display()))
		})?;
	}
	let beside = dest.with_extension(format!("png.part-{}", std::process::id()));
	let outcome = std::fs::write(&beside, png)
		.map_err(|e| format!("could not write {}: {e}", dest.display()))
		.and_then(|_| {
			std::fs::rename(&beside, dest)
				.map_err(|e| format!("could not write {}: {e}", dest.display()))
		});
	if outcome.is_err() {
		let _ = std::fs::remove_file(&beside);
	}
	outcome.map_err(ToolExecutionError::other)
}

/// What the model is told, as a record: where the image is, how it came out, and what it cost.
/// A small model that gets this in prose draws the image again; as fields, it answers.
fn report(path: &str, plan: &Plan, drawn: &Drawing) -> String {
	let cost = match (plan.engine, drawn.cost_usd) {
		(Engine::Local, _) => "nothing to pay".to_string(),
		(_, Some(usd)) => format!("about ${usd:.3}"),
		(_, None) => "at the service's price".to_string(),
	};
	let note = if drawn.square {
		"the service takes only a square, so that is what was drawn; you have not seen the \
		 image: do not say what it shows"
	} else {
		"you have not seen the image: do not say what it shows"
	};
	// In the transcript a record's fields come out in alphabetical order.
	json!({
		"engine": plan.engine_name(),
		"note": note,
		"path": path,
		"price": cost,
		"size": format!("{}×{}", drawn.width, drawn.height),
		"took": format!("{:.1}s", drawn.seconds),
	})
	.to_string()
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_prompt_becomes_a_file_name() {
		assert_eq!(
			default_path("a red fox in the snow"),
			"images/a-red-fox-in-the-snow.png"
		);
		assert_eq!(
			default_path("  A Teapot, enamel!  "),
			"images/a-teapot-enamel.png"
		);
		assert_eq!(
			default_path("one two three four five six seven eight"),
			"images/one-two-three-four-five-six.png",
			"six words at most"
		);
		// Forty letters at most, cut at the end of a word.
		assert_eq!(
			default_path("abcdefghi jklmnopqr stuvwxyz1 abcdefghi jklmnopqr"),
			"images/abcdefghi-jklmnopqr-stuvwxyz1-abcdefghi.png"
		);
		assert_eq!(
			default_path("supercalifragilisticexpialidocious and then some more words"),
			"images/supercalifragilisticexpialidocious-and.png"
		);
		assert_eq!(default_path("!!! ???"), "images/image.png");
		assert_eq!(
			default_path("teapot — enamel, 2 of 5!"),
			"images/teapot-enamel-2-of-5.png"
		);
	}

	#[test]
	fn a_file_already_there_is_left_alone() {
		let dir = std::env::temp_dir().join(format!(
			"refinery-image-gen-{}-{}",
			std::process::id(),
			std::time::SystemTime::now()
				.duration_since(std::time::UNIX_EPOCH)
				.map(|since| since.as_nanos())
				.unwrap_or_default()
		));
		let _ = std::fs::remove_dir_all(&dir);
		std::fs::create_dir_all(dir.join("images")).unwrap();
		let fox = dir.join("images").join("fox.png");
		assert_eq!(free_name(fox.clone()).unwrap(), fox);
		std::fs::write(&fox, b"an earlier fox").unwrap();
		let second = free_name(fox.clone()).unwrap();
		assert_eq!(second, dir.join("images").join("fox-2.png"));
		std::fs::write(&second, b"a second fox").unwrap();
		assert_eq!(
			free_name(fox.clone()).unwrap(),
			dir.join("images").join("fox-3.png")
		);
		assert_eq!(std::fs::read(&fox).unwrap(), b"an earlier fox");

		write(&second, b"the new one").unwrap();
		assert_eq!(
			std::fs::read(&second).unwrap(),
			b"the new one",
			"over the file it chose"
		);
		// A directory that is not there yet is made.
		let nested = dir.join("docs").join("ideas").join("teapot.png");
		write(&nested, b"png").unwrap();
		assert_eq!(std::fs::read(&nested).unwrap(), b"png");
		assert!(!nested.with_extension("png.part-123").exists());
		let _ = std::fs::remove_dir_all(&dir);
	}

	#[test]
	fn the_report_is_a_record_of_the_file_the_shape_and_the_price() {
		let local = image::planned(None, true, 0, "local", "").unwrap();
		let drawn = Drawing {
			png: Vec::new(),
			width: 512,
			height: 512,
			cost_usd: None,
			square: false,
			seconds: 9.57,
		};
		let record: serde_json::Value =
			serde_json::from_str(&report("images/fox.png", &local, &drawn)).unwrap();
		assert_eq!(
			record,
			json!({
				"engine": "local sd-turbo",
				"note": "you have not seen the image: do not say what it shows",
				"path": "images/fox.png",
				"price": "nothing to pay",
				"size": "512×512",
				"took": "9.6s",
			})
		);
		// A cloud image is priced by what it used, and a square asked for by default says why.
		let gpt = image::cloud::Cloud {
			base_url: "https://api.openai.com/v1".to_string(),
			api_key: "sk-not-a-key".to_string(),
			model: "gpt-image-1".to_string(),
		};
		let cloud = image::planned(Some(&gpt), true, 0, "cloud", "landscape").unwrap();
		let drawn = Drawing {
			png: Vec::new(),
			width: 1024,
			height: 1024,
			cost_usd: Some(0.01088),
			square: true,
			seconds: 21.4,
		};
		let record: serde_json::Value =
			serde_json::from_str(&report("images/teapot.png", &cloud, &drawn)).unwrap();
		assert_eq!(record["price"], "about $0.011");
		assert_eq!(record["size"], "1024×1024");
		assert_eq!(record["engine"], "cloud gpt-image-1");
		assert!(
			record["note"]
				.as_str()
				.unwrap()
				.starts_with("the service takes only a square")
		);
		// No price this can vouch for: the service's.
		let unpriced = Drawing {
			cost_usd: None,
			..drawn
		};
		let record: serde_json::Value =
			serde_json::from_str(&report("images/teapot.png", &cloud, &unpriced)).unwrap();
		assert_eq!(record["price"], "at the service's price");
	}
}
