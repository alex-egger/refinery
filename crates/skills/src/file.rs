//! How a SKILL.md is read: where it came from, the parsed file, and the parser's helpers.

use super::{MAX_DESCRIPTION_CHARS, MAX_NAME_CHARS, SKILL_FILE};
use refinery_base::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Source {
	/// Compiled into the binary.
	Builtin,
	/// `~/.config/refinery/skills/<name>/`.
	User,
	/// `<workspace>/.refinery/skills/<name>/`.
	Workspace,
}

impl Source {
	pub fn label(self) -> &'static str {
		match self {
			Self::Builtin => "built-in",
			Self::User => "user",
			Self::Workspace => "workspace",
		}
	}
}

/// A `SKILL.md` read into its parts. `body` is everything after the frontmatter.
#[derive(Debug, PartialEq, Eq)]
pub struct SkillFile<'a> {
	pub name: String,
	pub description: String,
	pub body: &'a str,
}

pub(super) fn cut(text: &str, max_chars: usize) -> String {
	if text.chars().count() <= max_chars {
		text.to_string()
	} else {
		let mut cut: String = text.chars().take(max_chars).collect();
		cut.push('…');
		cut
	}
}

/// What a skill is called: what a folder, a `name:` line and a task's `skills` list agree on.
fn valid_name(name: &str) -> bool {
	!name.is_empty()
		&& name.len() <= MAX_NAME_CHARS
		&& name
			.chars()
			.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '_'))
}

/// Read a `SKILL.md`: a `---` line, `name:` and `description:` lines, a `---` line, then the method.
pub fn parse_skill(text: &str) -> Result<SkillFile<'_>, Error> {
	let mut lines = text.split_inclusive('\n');
	let Some(first) = lines.next() else {
		return Err(format!("a {SKILL_FILE} starts with a `---` line").into());
	};
	if first.trim() != "---" {
		return Err(format!("a {SKILL_FILE} starts with a `---` line").into());
	}
	let (mut name, mut description) = (String::new(), String::new());
	// Counted from the start of `text`, so the body can be cut out of it.
	let mut offset = first.len();
	let mut closed = None;
	for line in lines {
		if line.trim() == "---" {
			closed = Some(offset + line.len());
			break;
		}
		offset += line.len();
		if let Some((key, value)) = line.split_once(':') {
			let value = value.trim().trim_matches(['"', '\'']).trim();
			match key.trim() {
				"name" => name = value.to_string(),
				"description" => description = value.to_string(),
				_ => {}
			}
		}
	}
	let body = closed
		.map(|end| text[end..].trim_start_matches(['\r', '\n']))
		.ok_or("the frontmatter never closes with `---`")?;
	if !valid_name(&name) {
		return Err(format!(
			"`{name}` is not a skill name: 1..={MAX_NAME_CHARS} of a-z, 0-9, `-` and `_`"
		)
		.into());
	}
	if description.is_empty() {
		return Err(format!("skill `{name}` has no description").into());
	}
	Ok(SkillFile {
		name,
		description: cut(&description, MAX_DESCRIPTION_CHARS),
		body,
	})
}
