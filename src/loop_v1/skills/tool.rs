//! The skill tool the model calls: list, load, and read.

use std::path::{Path, PathBuf};

use rig::tool::{Tool, ToolContext, ToolExecutionError};
use serde::Deserialize;
use serde_json::{Value, json};

use super::discovery::{discover_in, find, unknown_skill};
use super::loaded::{loaded_names, mark_loaded};

// ---------------------------------------------------------------------------------------
// The tool
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
pub struct SkillArgs {
	/// `list` (the default), `load`, or `read`.
	#[serde(default)]
	pub action: Option<String>,
	/// The skill's name, for `load` and `read`.
	#[serde(default)]
	pub name: Option<String>,
	/// A file inside the skill's folder, for `read`: `scripts/profile.py`.
	#[serde(default)]
	pub path: Option<String>,
}

pub struct SkillTool;

impl Tool for SkillTool {
	const NAME: &'static str = "skill";
	type Error = ToolExecutionError;
	type Args = SkillArgs;
	type Output = String;

	fn description(&self) -> String {
		"Skills on this machine: methods for kinds of work. `list` names them, `load` puts one into your instructions, `read` opens a file beside it."
			.to_string()
	}

	fn parameters(&self) -> Value {
		json!({"type":"object","properties":{
			"action":{"type":"string","enum":["list","load","read"],"description":"Default list"},
			"name":{"type":"string","description":"Skill name, for load and read"},
			"path":{"type":"string","description":"File inside the skill's folder, for read"}
		}})
	}

	async fn call(
		&self,
		_ctx: &mut ToolContext,
		args: Self::Args,
	) -> Result<String, Self::Error> {
		exec_in(
			args,
			&crate::loop_v1::tools::workspace::workspace_root(),
			crate::loop_v1::dotenv::user_config_dir().map(|dir| dir.join("skills")),
		)
	}
}

/// The tool's answer for `workspace`, with the user's skills folder named.
pub(crate) fn exec_in(
	args: SkillArgs,
	workspace: &Path,
	user_dir: Option<PathBuf>,
) -> Result<String, ToolExecutionError> {
	let action = args.action.as_deref().map(str::trim).unwrap_or("list");
	let discovery = discover_in(workspace, user_dir);
	match action {
		"" | "list" => {
			let mut out = format!("skill: {} installed\n", discovery.skills.len());
			let loaded = loaded_names();
			for skill in &discovery.skills {
				let mark = if loaded.contains(&skill.name) {
					" (loaded)"
				} else {
					""
				};
				out.push_str(&format!(
					"- {} [{}]{} — {}\n",
					skill.name,
					skill.source.label(),
					mark,
					skill.description
				));
			}
			for problem in &discovery.problems {
				out.push_str(&format!("! {problem}\n"));
			}
			if discovery.skills.is_empty() {
				out.push_str(
					"(none; one is a folder with a SKILL.md under .refinery/skills/)\n",
				);
			}
			Ok(out)
		}
		"load" => {
			let name = required(&args.name, "load needs the skill's `name`")?;
			let skill = find(&discovery.skills, name)
				.ok_or_else(|| ToolExecutionError::other(unknown_skill(name, &discovery)))?;
			let body = skill.body()?;
			mark_loaded(skill);
			let files = skill.files();
			let beside = if files.is_empty() {
				String::new()
			} else {
				format!(
					"\nfiles beside it (read with action 'read'): {}\n",
					files.join(", ")
				)
			};
			Ok(format!(
				"skill: loaded `{}` ({}: {}). It is below for the rest of this turn, and in your instructions from your next turn.\n\n# Skill: {}\n{}\n{}{beside}",
				skill.name,
				skill.source.label(),
				skill.origin(),
				skill.name,
				skill.description,
				body
			))
		}
		"read" => {
			let name = required(&args.name, "read needs the skill's `name`")?;
			let path = required(&args.path, "read needs the file's `path`")?;
			let skill = find(&discovery.skills, name)
				.ok_or_else(|| ToolExecutionError::other(unknown_skill(name, &discovery)))?;
			let text = skill.read(path)?;
			Ok(format!("skill: {name}/{path}\n{text}"))
		}
		other => Err(ToolExecutionError::other(format!(
			"action must be list, load or read, not `{other}`"
		))),
	}
}

fn required<'a>(
	value: &'a Option<String>,
	message: &str,
) -> Result<&'a str, ToolExecutionError> {
	value
		.as_deref()
		.map(str::trim)
		.filter(|value| !value.is_empty())
		.ok_or_else(|| ToolExecutionError::other(message.to_string()))
}
