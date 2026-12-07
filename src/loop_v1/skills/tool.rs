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
		// The budget hook records what the last completion turn was allowed to call; before the
		// first turn there is nothing to check a method against.
		let exposed = crate::loop_v1::budget::active_budget().effective_active_tools();
		exec_in(
			args,
			&crate::loop_v1::tools::workspace::workspace_root(),
			crate::loop_v1::dotenv::user_config_dir().map(|dir| dir.join("skills")),
			exposed.as_deref(),
		)
	}
}

/// The tool's answer for `workspace`, with the user's skills folder named. `exposed` is what the
/// session's model can call, when that is known; `None` checks nothing.
pub(crate) fn exec_in(
	args: SkillArgs,
	workspace: &Path,
	user_dir: Option<PathBuf>,
	exposed: Option<&[String]>,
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
			if let Some(exposed) = exposed {
				check_exposure(&skill.name, &body, exposed)?;
			}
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

/// The native tools a text names: a backticked span that is exactly a tool the registry mounts.
///
/// Prompts and methods also backtick parameter and field names (`compact`, `symbol`, `ranges`),
/// so a span counts only when the root registry has a tool by that name.
pub(crate) fn native_tools_named(text: &str) -> std::collections::BTreeSet<&'static str> {
	text.split('`')
		.skip(1)
		.step_by(2)
		.map(str::trim)
		.filter_map(|span| {
			crate::loop_v1::catalog::ROOT_NATIVE_TOOL_NAMES
				.iter()
				.find(|name| **name == span)
				.copied()
		})
		.collect()
}

/// Refuse a method that tells its reader to call a tool the reader is not given.
///
/// `skill load` runs in the root session, whose exposed set is the orchestrator mode, the model
/// ceiling and the environment. A Mayor is given `skill` and no `csv_profile`, so a method built
/// on profiling a table would send it to a tool that answers "withheld by the active role/model
/// tool policy" on every call.
pub(crate) fn check_exposure(
	name: &str,
	body: &str,
	exposed: &[String],
) -> Result<(), ToolExecutionError> {
	let missing: Vec<&str> = native_tools_named(body)
		.iter()
		.copied()
		.filter(|tool| !exposed.iter().any(|given| given.as_str() == *tool))
		.collect();
	if missing.is_empty() {
		return Ok(());
	}
	let owner = crate::loop_v1::swarm::specialist_role_for_skill(name)
		.map(|owner| {
			format!(
				" Its method belongs to the `{owner}` role: delegate the work with `delegate_task`."
			)
		})
		.unwrap_or_default();
	Err(ToolExecutionError::other(format!(
		"skill `{name}` names tools this session is not given: {}.{owner}",
		missing.join(", ")
	)))
}
