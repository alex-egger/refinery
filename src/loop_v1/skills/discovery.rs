//! Finding the skills of a workspace: the built-ins, the user's, then the workspace's.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};

use super::builtin::BUILTINS;
use super::file::{Source, parse_skill};
use super::skill::Skill;
use super::slashes;
use super::{MAX_META_BYTES, MAX_SKILLS, SKILL_FILE};

/// What is installed, and what could not be read as a skill.
#[derive(Debug, Default)]
pub(crate) struct Discovery {
	/// By name, at most [`MAX_SKILLS`].
	pub skills: Vec<Skill>,
	/// Folders with a `SKILL.md` that would not read as one.
	pub problems: Vec<String>,
}

/// The first `max` bytes of `path`, as text.
fn read_head(path: &Path, max: u64) -> std::io::Result<String> {
	let file = std::fs::File::open(path)?;
	let mut bytes = Vec::new();
	file.take(max).read_to_end(&mut bytes)?;
	Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// Every skill in reach of `workspace`: the built-ins, the user's, then the workspace's, each
/// later source taking a name over.
pub(crate) fn discover(workspace: &Path) -> Discovery {
	discover_in(
		workspace,
		crate::loop_v1::dotenv::user_config_dir().map(|dir| dir.join("skills")),
	)
}

/// [`discover`] with the user's folder named, so a test can supply its own.
pub(crate) fn discover_in(workspace: &Path, user_dir: Option<PathBuf>) -> Discovery {
	let mut by_name: BTreeMap<String, Skill> = BTreeMap::new();
	let mut problems = Vec::new();
	for (name, text) in BUILTINS {
		match parse_skill(text) {
			Ok(file) => {
				by_name.insert(
					file.name.to_string(),
					Skill {
						name: file.name.to_string(),
						description: file.description.to_string(),
						source: Source::Builtin,
						dir: None,
					},
				);
			}
			Err(error) => problems.push(format!("built-in `{name}`: {error}")),
		}
	}
	for (source, root) in [
		(Source::User, user_dir),
		(
			Source::Workspace,
			Some(workspace.join(".refinery").join("skills")),
		),
	] {
		let Some(root) = root else {
			continue;
		};
		let Ok(entries) = std::fs::read_dir(&root) else {
			continue;
		};
		for entry in entries.flatten() {
			let dir = entry.path();
			let path = dir.join(SKILL_FILE);
			if !path.is_file() {
				continue;
			}
			match read_head(&path, MAX_META_BYTES)
				.map_err(|error| error.to_string())
				.and_then(|head| {
					parse_skill(&head)
						.map(|file| (file.name.to_string(), file.description.to_string()))
				}) {
				Ok((name, description)) => {
					by_name.insert(
						name.clone(),
						Skill {
							name,
							description,
							source,
							dir: Some(dir),
						},
					);
				}
				Err(error) => problems.push(format!("{}: {error}", slashes(&path))),
			}
		}
	}
	let mut skills: Vec<Skill> = by_name.into_values().collect();
	if skills.len() > MAX_SKILLS {
		problems.push(format!(
			"{} skills installed; the {}th by name and the rest are ignored",
			skills.len(),
			MAX_SKILLS + 1
		));
		skills.truncate(MAX_SKILLS);
	}
	Discovery { skills, problems }
}

pub(crate) fn find<'a>(skills: &'a [Skill], name: &str) -> Option<&'a Skill> {
	skills.iter().find(|skill| skill.name == name)
}

/// Why a name is not a skill, and what is.
pub(crate) fn unknown_skill(name: &str, discovery: &Discovery) -> String {
	let installed = if discovery.skills.is_empty() {
		"(none)".to_string()
	} else {
		discovery
			.skills
			.iter()
			.map(|skill| skill.name.as_str())
			.collect::<Vec<_>>()
			.join(", ")
	};
	format!("unknown skill `{name}`; installed: {installed}")
}
