//! A tool that is named and not built.
//!
//! `image_read` has its name, what it is for, and the arguments it will take. Its `call` is a
//! `todo!` that says what is left. It is mounted nowhere, so no model can reach it: a `todo!()`
//! a model could call would end a run with a panic. The test below keeps it that way. Building it
//! means writing its `call` and its tests, then adding it where `csv_profile` is registered, and
//! taking its name off [`PLANNED`].

use rig::tool::{Tool, ToolContext, ToolExecutionError};
use serde::Deserialize;
use serde_json::{Value, json};

/// Every tool that is named here, by the name it will be mounted under.
pub(crate) const PLANNED: &[&str] = &["image_read"];

#[derive(Debug, Clone, Deserialize)]
pub struct ImageReadArgs {
	/// An image in the workspace: PNG, JPEG or WebP.
	pub file: String,
	/// What to look at, when the question is a narrow one.
	#[serde(default)]
	pub question: Option<String>,
}

/// For any role that has to see a diagram, a photo or a frame.
pub struct ImageRead;

impl Tool for ImageRead {
	const NAME: &'static str = "image_read";
	type Error = ToolExecutionError;
	type Args = ImageReadArgs;
	type Output = String;

	fn description(&self) -> String {
		"What is in an image file in the workspace, in a sentence or two, or as the answer to a question about it."
			.to_string()
	}

	fn parameters(&self) -> Value {
		json!({"type":"object","properties":{
			"file":{"type":"string","description":"An image in the workspace"},
			"question":{"type":"string","description":"What to look at, when the question is a narrow one"}
		},"required":["file"]})
	}

	async fn call(
		&self,
		_ctx: &mut ToolContext,
		args: Self::Args,
	) -> Result<String, Self::Error> {
		let _ = args;
		todo!(
			"image_read: needs a model that sees images. Resolve the path through \
			 `resolve_workspace_path`, bound the file's size as `pdf_read` bounds its own, and \
			 send it to the provider's vision model with the question. With the model on this \
			 machine, ask the engine, which serves a vision model on a second port"
		)
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::loop_v1::{
		swarm::role_launch::CANONICAL_ROLE_NAMES,
		tools::{ROOT_NATIVE_TOOL_NAMES, ToolRegistry, tool_pack::ToolPackRequest},
	};

	/// A `todo!()` is a panic. So long as a tool's body is one, it is mounted nowhere: not in the
	/// root's registry, and in no worker's pack.
	#[test]
	fn a_planned_tool_is_mounted_nowhere_until_its_body_is_written() {
		let named = [<ImageRead as Tool>::NAME];
		assert_eq!(named, PLANNED);
		let mut mounted: Vec<String> = ToolRegistry::new_lazy(&[])
			.server
			.snapshot()
			.names()
			.map(str::to_string)
			.collect();
		for role in CANONICAL_ROLE_NAMES {
			for name in
				super::super::tool_pack::compile(&ToolPackRequest::new(role, 1, 4)).names
			{
				mounted.push((*name).to_string());
			}
		}
		for name in named {
			assert!(
				!mounted.iter().any(|live| live == name),
				"`{name}` is mounted with a `todo!()` for its body"
			);
			assert!(!ROOT_NATIVE_TOOL_NAMES.contains(&name));
		}
	}

	#[test]
	fn a_planned_tool_takes_the_arguments_it_names() {
		assert!(
			serde_json::from_value::<ImageReadArgs>(json!({})).is_err(),
			"`file` is required"
		);
		let args: ImageReadArgs =
			serde_json::from_value(json!({ "file": "assets/wiring.png" })).unwrap();
		assert_eq!(args.file, "assets/wiring.png");
		assert!(args.question.is_none());
	}
}
