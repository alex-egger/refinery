//! What a skill is once found: its name, description, source and folder, and what it can do.

use std::path::{Component, Path, PathBuf};

use rig::tool::ToolExecutionError;

use super::builtin::builtin;
use super::file::{Source, parse_skill};
use super::{MAX_BODY_BYTES, MAX_LISTED_FILES, SKILL_FILE};
use crate::loop_v1::tools::workspace::{
	MAX_TOOL_FILE_BYTES, is_secret_path, read_bounded_utf8,
};

/// One installed skill.
#[derive(Debug, Clone)]
pub(crate) struct Skill {
	pub name: String,
	pub description: String,
	pub source: Source,
	/// The skill's folder; `None` for one compiled into the binary.
	pub dir: Option<PathBuf>,
}

impl Skill {
	/// The whole `SKILL.md`: embedded, or read from the folder within the size cap.
	fn text(&self) -> Result<String, ToolExecutionError> {
		match &self.dir {
			Some(dir) => read_bounded_utf8(&dir.join(SKILL_FILE), MAX_BODY_BYTES),
			None => builtin(&self.name).map(str::to_string).ok_or_else(|| {
				ToolExecutionError::other(format!("built-in skill `{}` is missing", self.name))
			}),
		}
	}

	pub(crate) fn body(&self) -> Result<String, ToolExecutionError> {
		parse_skill(&self.text()?)
			.map(|file| file.body.to_string())
			.map_err(ToolExecutionError::other)
	}

	/// Where the skill comes from, as a person reads it: a folder, or "built in".
	pub(crate) fn origin(&self) -> String {
		match &self.dir {
			Some(dir) => dir.display().to_string(),
			None => "built in".to_string(),
		}
	}

	/// The files beside the method, by path relative to the skill's folder.
	pub(crate) fn files(&self) -> Vec<String> {
		let Some(root) = &self.dir else {
			return Vec::new();
		};
		let mut files = Vec::new();
		let mut stack = vec![(root.clone(), 0usize)];
		while let Some((dir, depth)) = stack.pop() {
			let Ok(entries) = std::fs::read_dir(&dir) else {
				continue;
			};
			for entry in entries.flatten() {
				let path = entry.path();
				// A link can leave the folder, where this skill may not read.
				if entry.file_type().is_ok_and(|kind| kind.is_symlink()) {
					continue;
				}
				if path
					.file_name()
					.and_then(|name| name.to_str())
					.is_none_or(|name| name.starts_with('.'))
				{
					continue;
				}
				if path.is_dir() {
					if depth < 2 {
						stack.push((path, depth + 1));
					}
					continue;
				}
				if depth == 0
					&& path.file_name().and_then(|name| name.to_str()) == Some(SKILL_FILE)
				{
					continue;
				}
				if let Ok(relative) = path.strip_prefix(root)
					&& files.len() < MAX_LISTED_FILES
				{
					files.push(slashes(relative));
				}
			}
		}
		files.sort();
		files
	}

	/// One text file from inside the skill's folder, and only from there.
	pub(crate) fn read(&self, relative: &str) -> Result<String, ToolExecutionError> {
		let Some(root) = &self.dir else {
			return Err(ToolExecutionError::other(format!(
				"`{}` is built in and has no files beyond its text",
				self.name
			)));
		};
		let relative = relative.trim();
		if Path::new(relative)
			.components()
			.any(|component| !matches!(component, Component::Normal(_)))
		{
			return Err(ToolExecutionError::other(
				"path must be a file inside the skill's folder, such as scripts/profile.py",
			));
		}
		let file = root.join(relative);
		if is_secret_path(&file) {
			return Err(ToolExecutionError::other(format!(
				"refused: `{relative}` looks like a credentials file"
			)));
		}
		let Ok(file) = file.canonicalize() else {
			return Err(ToolExecutionError::other(format!(
				"`{relative}` is not in this skill"
			)));
		};
		let root = root.canonicalize().unwrap_or_else(|_| root.clone());
		if !file.starts_with(&root) || !file.is_file() {
			return Err(ToolExecutionError::other(format!(
				"refused: `{relative}` is not a file inside the skill's folder"
			)));
		}
		read_bounded_utf8(&file, MAX_TOOL_FILE_BYTES)
	}
}

/// A path as the model reads it: forward slashes on every platform, the way an anchor is written.
pub(crate) fn slashes(path: &Path) -> String {
	#[cfg(windows)]
	{
		path.to_string_lossy().replace('\\', "/")
	}
	#[cfg(not(windows))]
	{
		path.display().to_string()
	}
}
