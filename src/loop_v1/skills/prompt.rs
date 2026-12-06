//! The skills part of the system prompt: the index, then the methods loaded this run.

use std::path::{Path, PathBuf};

use super::INDEX_DESCRIPTION_CHARS;
use super::discovery::{discover_in, find, unknown_skill};
use super::file::cut;
use super::loaded::{forget_missing, loaded_names};

/// The part of the system prompt about skills: an index of what is installed, then the methods
/// loaded this run.
pub(crate) fn prompt_section(workspace: &Path) -> String {
	prompt_section_in(
		workspace,
		crate::loop_v1::dotenv::user_config_dir().map(|dir| dir.join("skills")),
	)
}

/// [`prompt_section`] with the user's folder named, so a test can supply its own.
pub(crate) fn prompt_section_in(workspace: &Path, user_dir: Option<PathBuf>) -> String {
	let discovery = discover_in(workspace, user_dir);
	if discovery.skills.is_empty() {
		return String::new();
	}
	forget_missing(&discovery.skills);
	let loaded = loaded_names();
	let mut out = String::from(
		"\n\n---\n# Skills\nMethods for kinds of work, loaded with `skill` (action: 'load') before a task they fit. A loaded skill stays in these instructions until refinery closes.\n",
	);
	for skill in &discovery.skills {
		let mark = if loaded.contains(&skill.name) {
			" (loaded)"
		} else {
			""
		};
		out.push_str(&format!(
			"- {}{mark} — {}\n",
			skill.name,
			cut(&skill.description, INDEX_DESCRIPTION_CHARS)
		));
	}
	for skill in discovery
		.skills
		.iter()
		.filter(|skill| loaded.contains(&skill.name))
	{
		match skill.body() {
			Ok(body) => out.push_str(&format!("\n## Loaded skill: {}\n{body}\n", skill.name)),
			Err(error) => out.push_str(&format!(
				"\n## Loaded skill: {}\n(it could not be read: {error})\n",
				skill.name
			)),
		}
	}
	out
}

/// The methods of `names` in order, for a subagent's instructions; `Err` names the first that
/// is not installed.
pub(crate) fn bodies(workspace: &Path, names: &[String]) -> Result<String, String> {
	bodies_in(
		workspace,
		crate::loop_v1::dotenv::user_config_dir().map(|dir| dir.join("skills")),
		names,
	)
}

/// [`bodies`] with the user's folder named, so a test can supply its own.
pub(crate) fn bodies_in(
	workspace: &Path,
	user_dir: Option<PathBuf>,
	names: &[String],
) -> Result<String, String> {
	let discovery = discover_in(workspace, user_dir);
	let mut out = String::new();
	for name in names {
		let skill =
			find(&discovery.skills, name).ok_or_else(|| unknown_skill(name, &discovery))?;
		out.push_str(&format!(
			"\n\n# Skill: {name}\n{}\n",
			skill
				.body()
				.map_err(|error| format!("skill `{name}`: {error}"))?
		));
	}
	Ok(out)
}
