//! What is attacked: a file of the workspace or the text as given, its name, its slug, and
//! the paragraph about it that the report and the prompts open with.

use std::path::Path;

use crate::loop_v1::tools::workspace::{display_relative, resolve_workspace_path};

/// The text given by hand is cut here before it is quoted into five prompts; a file is not
/// cut, because the leaves read it themselves.
const MAX_TARGET_TEXT_CHARS: usize = 8_000;

/// A slug stops here, so a target of any name still writes a report whose path fits a line.
const MAX_SLUG_CHARS: usize = 40;

/// A target of a red team: a file of the workspace, read by the leaves themselves, or the
/// text as it was given, carried whole into every prompt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Target {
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
	pub(crate) fn name(&self) -> &str {
		match self {
			Self::File { name, .. } | Self::Text { name, .. } => name,
		}
	}

	/// The report's file name without its extension: the name as a path may carry it.
	pub(crate) fn slug(&self) -> &str {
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
pub(crate) fn resolve_target(arg: &str) -> Result<Target, String> {
	let arg = arg.trim();
	if arg.is_empty() {
		return Err("`/redteam` needs a file of the workspace or the text itself".to_string());
	}
	if let Ok(path) = resolve_workspace_path(arg)
		&& path.is_file()
	{
		let name = file_stem_name(&path);
		return Ok(Target::File {
			slug: slug(&name),
			name,
			relative: display_relative(&path),
		});
	}
	if looks_like_path(arg) {
		return Err(format!(
			"no file '{arg}' in this workspace; give a file of the workspace, or the text itself"
		));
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
mod tests {
	use super::*;
	use crate::loop_v1::tools::workspace::{SwarmTaskContext, with_task_workspace};

	struct Scratch(std::path::PathBuf);

	impl Scratch {
		fn new() -> Self {
			let dir = std::env::temp_dir().join(format!(
				"refinery-redteam-target-{}-{}",
				std::process::id(),
				std::time::SystemTime::now()
					.duration_since(std::time::UNIX_EPOCH)
					.expect("clock")
					.as_nanos()
			));
			std::fs::create_dir_all(&dir).expect("temp dir");
			// The system's own path for it, without Windows' verbatim prefix: a workspace is
			// compared canonicalized.
			Self(crate::loop_v1::paths::canonicalize(&dir).expect("temp dir"))
		}

		fn path(&self) -> &std::path::Path {
			&self.0
		}
	}

	impl Drop for Scratch {
		fn drop(&mut self) {
			let _ = std::fs::remove_dir_all(&self.0);
		}
	}

	async fn resolve_in(scratch: &Scratch, arg: &str) -> Result<Target, String> {
		let mut context = SwarmTaskContext::new_root(1, 4);
		context.root = scratch.path().to_path_buf();
		with_task_workspace(context, async { resolve_target(arg) }).await
	}

	#[tokio::test]
	async fn a_file_of_the_workspace_is_named_by_its_stem() {
		let scratch = Scratch::new();
		std::fs::write(scratch.path().join("design_notes.md"), "the plan\n").unwrap();
		let target = resolve_in(&scratch, "design_notes.md")
			.await
			.expect("file target");
		assert_eq!(target.name(), "design notes");
		assert_eq!(target.slug(), "design-notes");
		assert!(
			target
				.paragraph()
				.contains("`design_notes.md` in this workspace")
		);
		let Target::File { relative, .. } = target else {
			panic!("a file target");
		};
		assert_eq!(relative, "design_notes.md");
	}

	#[tokio::test]
	async fn a_path_that_answers_with_no_file_is_refused_and_a_sentence_is_text() {
		let scratch = Scratch::new();
		let error = resolve_in(&scratch, "docs/missing-plan.md")
			.await
			.expect_err("a missing file is refused");
		assert!(error.contains("no file 'docs/missing-plan.md'"), "{error}");
		let target = resolve_in(&scratch, "review the drone plan")
			.await
			.expect("a sentence is text");
		assert_eq!(target.name(), "review the drone plan");
	}

	#[test]
	fn a_path_outside_the_workspace_is_never_taken() {
		let error = resolve_target("/etc/hosts").expect_err("outside is refused");
		assert!(error.contains("no file '/etc/hosts'"), "{error}");
	}

	#[test]
	fn a_slug_is_lower_dashes_capped_and_never_empty() {
		assert_eq!(
			slug("Design Notes: API Plan (v2)"),
			"design-notes-api-plan-v2"
		);
		assert_eq!(slug("  "), "target");
		assert_eq!(
			slug("数据"),
			"target",
			"a name of no ascii letters has no slug"
		);
		let long =
			slug("a very long target name that goes well past forty characters of prose");
		assert!(long.len() <= MAX_SLUG_CHARS, "{long}");
		assert!(long.starts_with("a-very-long"), "{long}");
		assert!(!long.ends_with('-'), "{long}");
	}

	#[test]
	fn a_text_target_is_named_by_its_first_words_and_cut_at_the_cap() {
		assert_eq!(
			name_for_text("launch the satellite early and tell no one about it"),
			"launch the satellite early and tell no one"
		);
		assert_eq!(name_for_text("one"), "one");
		let long = "word ".repeat(4000);
		let name = name_for_text(&long);
		assert!(name.chars().count() <= 61, "{name}");
		let body = cut_chars(&long, MAX_TARGET_TEXT_CHARS);
		assert!(body.len() < MAX_TARGET_TEXT_CHARS + 60);
		assert!(body.contains("the text was cut at"));
		assert_eq!(cut_chars("short", MAX_TARGET_TEXT_CHARS), "short");
	}

	#[test]
	fn a_targets_paragraph_quotes_a_text_and_names_a_file() {
		let text = Target::Text {
			name: "the plan".to_string(),
			slug: "the-plan".to_string(),
			body: "two lines\nof text".to_string(),
		};
		assert!(text.paragraph().contains("> two lines\n> of text"));
	}
}
