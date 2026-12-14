//! `image_gen`: an image drawn into the workspace, on this machine or on the provider's image
//! model.

use refinery_base::error::Context as _;
use refinery_base::{ToolCostUsd, tool_impl};
use std::path::{Path, PathBuf};

use rig::tool::{ToolContext, ToolExecutionError};
use serde::Deserialize;
use serde_json::json;

use crate::{Drawing, Engine, Plan};
use refinery_tools::workspace::{display_relative, resolve_workspace_path};

/// What a file name made from the prompt keeps of it: this many words, this many letters.
const NAME_WORDS: usize = 6;
const NAME_CHARS: usize = 40;

#[derive(Debug, Clone, Deserialize)]
pub struct ImageGenArgs {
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

pub struct ImageGen;

tool_impl! {
	ImageGen {
		name: "image_gen",
		args: ImageGenArgs,
		description: "Draw an image into the workspace as a PNG and give its path. You do not see the result, \
				 so say what you asked for, not what it shows. `engine` \"local\" is SD-Turbo on this \
				 machine: free, private, 512 px, about fifteen seconds. \"cloud\" is the provider's image \
				 model: sharper, about one US cent. Default: cloud where the provider has one, else \
				 local.",
		parameters: json!({"type":"object","required":["prompt"],"properties":{
					"prompt":{"type":"string","description":"What to draw, as a short caption"},
					"path":{"type":"string","description":"PNG path under the workspace. Default images/<prompt>.png"},
					"engine":{"type":"string","enum":["local","cloud"],"description":"local: SD-Turbo on this machine. cloud: the provider's image model"},
					"aspect":{"type":"string","enum":["square","landscape","portrait"],"description":"Default square"}
				}}),
		context: ctx,
		call: args => draw(ctx, args).await,
	}
}

async fn draw(
	ctx: &mut ToolContext,
	args: ImageGenArgs,
) -> Result<String, ToolExecutionError> {
	let prompt = args.prompt.trim();
	if prompt.is_empty() {
		return Err(ToolExecutionError::other("prompt cannot be empty"));
	}
	let plan = crate::plan(
		args.engine.as_deref().unwrap_or_default(),
		args.aspect.as_deref().unwrap_or_default(),
	)?;
	let (dest, path) = target(args.path.as_deref(), prompt)?;
	let drawn = crate::draw(&plan, prompt).await?;
	publish_price(ctx, &drawn);
	write(&dest, &drawn.png)?;
	Ok(report(&path, &plan, &drawn))
}

/// Say what the drawing charged on the call itself, so the ledger's row for it carries the
/// price instead of only the result line. A drawing that cost nothing to know publishes
/// nothing, and the row keeps no cost.
pub(crate) fn publish_price(ctx: &mut ToolContext, drawn: &Drawing) {
	if let Some(usd) = drawn.cost_usd {
		let _ = ctx.insert_result(ToolCostUsd(usd));
	}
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
		None => refinery_tools::workspace::workspace_root().join(default_path(prompt)),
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
		.context(format!("could not write {}", dest.display()))
		.and_then(|_| {
			std::fs::rename(&beside, dest)
				.context(format!("could not write {}", dest.display()))
		});
	if outcome.is_err() {
		let _ = std::fs::remove_file(&beside);
	}
	outcome.map_err(ToolExecutionError::from)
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
mod tests;
