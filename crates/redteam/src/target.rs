//! What is attacked: a file of the workspace or the text as given, its name, its slug, and
//! the paragraph about it that the report and the prompts open with.

use std::path::Path;

use refinery_base::Error;
use refinery_tools::workspace::{display_relative, resolve_workspace_path};

/// The text given by hand is cut here before it is quoted into five prompts; a file is not
/// cut, because the leaves read it themselves.
const MAX_TARGET_TEXT_CHARS: usize = 8_000;

/// A slug stops here, so a target of any name still writes a report whose path fits a line.
const MAX_SLUG_CHARS: usize = 40;

/// A target of a red team: a file of the workspace, read by the leaves themselves, or the
/// text as it was given, carried whole into every prompt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
	/// `name` is the file's stem as a person reads it; `relative` is the path as the leaves
	/// open it, always inside the workspace.
	File {
		name: String,
		slug: String,
		relative: String,
	},
	/// `name` is the text's first words; `body` is the text, cut at
	/// [`MAX_TARGET_TEXT_CHARS`] with a note when it was cut.
	Text {
		name: String,
		slug: String,
		body: String,
	},
}

impl Target {
	/// The target's name, as the card and the report's title carry it.
	pub fn name(&self) -> &str {
		match self {
			Self::File { name, .. } | Self::Text { name, .. } => name,
		}
	}

	/// The report's file name without its extension: the name as a path may carry it.
	pub fn slug(&self) -> &str {
		match self {
			Self::File { slug, .. } | Self::Text { slug, .. } => slug,
		}
	}

	/// The paragraph about the target that opens the report and every prompt.
	pub(crate) fn paragraph(&self) -> String {
		match self {
			Self::File { relative, .. } => format!(
				"The target is the file `{relative}` in this workspace, read as it stands."
			),
			Self::Text { body, .. } => format!(
				"The target is the text as it was given:\n\n{}",
				blockquote(body)
			),
		}
	}
}

/// Read the argument of `/redteam`: a file of the workspace when one answers, the text
/// itself otherwise. A name that looks like a path but answers with no file is refused, so a
/// typo never turns a file's name into the text that is attacked.
pub fn resolve_target(arg: &str) -> Result<Target, Error> {
	let arg = arg.trim();
	if arg.is_empty() {
		return Err("`/redteam` needs a file of the workspace or the text itself".into());
	}
	let refused = match resolve_workspace_path(arg) {
		Ok(path) if path.is_file() => {
			let name = file_stem_name(&path);
			return Ok(Target::File {
				slug: slug(&name),
				name,
				relative: display_relative(&path),
			});
		}
		Ok(_) => None,
		// The reason is kept: a path the workspace refuses reads exactly like a typo without
		// it, and the one who typed it is the one who can act on the difference.
		Err(reason) => Some(reason.to_string()),
	};
	if looks_like_path(arg) {
		let why = refused
			.map(|reason| format!(" ({reason})"))
			.unwrap_or_default();
		return Err(format!(
			"no file '{arg}' in this workspace{why}; give a file of the workspace, or the text itself"
		)
		.into());
	}
	let name = name_for_text(arg);
	Ok(Target::Text {
		slug: slug(&name),
		name,
		body: cut_chars(arg, MAX_TARGET_TEXT_CHARS),
	})
}

/// Whether an argument reads as a path to a file: it names one across directories, or it
/// ends like a file with an extension. A plain sentence is the text itself.
fn looks_like_path(arg: &str) -> bool {
	if arg.contains('/') || arg.contains('\\') {
		return true;
	}
	let last = arg.split_whitespace().next_back().unwrap_or("");
	match last.rsplit_once('.') {
		Some((stem, extension)) => {
			!stem.is_empty()
				&& !extension.is_empty()
				&& extension.len() <= 6
				&& extension.chars().all(|c| c.is_ascii_alphanumeric())
		}
		None => false,
	}
}

/// A file's stem as a person reads it: `design_notes.md` is `design notes`.
fn file_stem_name(path: &Path) -> String {
	let stem = path
		.file_stem()
		.and_then(|stem| stem.to_str())
		.unwrap_or_default()
		.replace(['_', '-'], " ");
	let trimmed = stem.trim();
	if trimmed.is_empty() {
		"target".to_string()
	} else {
		trimmed.to_string()
	}
}

/// A text target's name: its first words, cut where a card line would fold.
fn name_for_text(text: &str) -> String {
	let joined = text
		.split_whitespace()
		.take(8)
		.collect::<Vec<_>>()
		.join(" ");
	if joined.chars().count() > 60 {
		let mut cut: String = joined.chars().take(60).collect();
		cut.push('…');
		cut
	} else {
		joined
	}
}

/// `text` cut at `max` characters on a character boundary, with a note when it was cut.
fn cut_chars(text: &str, max: usize) -> String {
	if text.chars().count() <= max {
		return text.to_string();
	}
	let mut cut: String = text.chars().take(max).collect();
	cut.push_str(&format!("\n\n(the text was cut at {max} characters)"));
	cut
}

/// A slug from a name: lowercase, dashes where anything else stood, trimmed, and never
/// longer than [`MAX_SLUG_CHARS`]. A name of nothing but punctuation becomes `target`.
pub(crate) fn slug(name: &str) -> String {
	let mut out = String::new();
	let mut at_dash = true;
	for character in name.chars() {
		if out.len() >= MAX_SLUG_CHARS {
			break;
		}
		if character.is_ascii_alphanumeric() {
			out.push(character.to_ascii_lowercase());
			at_dash = false;
		} else if !at_dash {
			out.push('-');
			at_dash = true;
		}
	}
	while out.ends_with('-') {
		out.pop();
	}
	if out.is_empty() {
		out.push_str("target");
	}
	out
}

/// Every line of `text` as a quote, so a hand-given target reads as one voice in the prompts
/// and in the report.
fn blockquote(text: &str) -> String {
	text.lines()
		.map(|line| format!("> {line}"))
		.collect::<Vec<_>>()
		.join("\n")
}

#[cfg(test)]
mod tests;
