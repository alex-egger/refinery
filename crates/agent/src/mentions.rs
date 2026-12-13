//! `@path` in a prompt, as the model reads it: every mention with the file under it, a
//! directory's children, or a line saying why neither. And the `$` shell line: a prompt that is
//! a command of the user's own, and what a run leaves in front of the next prompt.

use std::{
	fs,
	path::{Component, Path},
};

use refinery_base::paths::CanonicalizeExt;
use refinery_tools::workspace::{has_nul_byte, is_secret_path, workspace_root};

use refinery_tui::mentions::mentions;

/// A file up to this size comes along with the prompt; a larger one is named for `read_file`.
const FILE_CAP: usize = 64 * 1024;
/// Everything a prompt brings along, at most.
const TOTAL_CAP: usize = 128 * 1024;
const DIR_LISTING: usize = 40;

/// The prompt as the model reads it: what was typed, then every `@path` in it with the file
/// under it, a directory's children, or a line saying why neither.
pub(crate) fn expand(prompt: &str) -> String {
	let found = mentions(prompt);
	if found.is_empty() {
		return prompt.to_string();
	}
	let root = workspace_root();
	let mut budget = TOTAL_CAP;
	let mut out = String::from(prompt);
	for mention in found {
		out.push_str("\n\n");
		out.push_str(&attach(&root, &mention, &mut budget));
	}
	out
}

fn attach(root: &Path, mention: &str, budget: &mut usize) -> String {
	let relative = Path::new(mention);
	if relative.is_absolute()
		|| relative
			.components()
			.any(|part| part == Component::ParentDir)
	{
		return format!("@{mention} — paths are relative to the workspace");
	}
	let full = root.join(relative);
	// The prompt goes to the provider, so what the sandbox keeps to itself stays out of it: a
	// key, first of all.
	if is_secret_path(&full) {
		return format!("@{mention} — that file stays out of prompts; it holds credentials");
	}
	let (Ok(full), Ok(root)) = (full.canonicalize_plain(), root.canonicalize_plain()) else {
		return format!("@{mention} — not found in the workspace");
	};
	// A link in the workspace can point out of it.
	if !full.starts_with(&root) {
		return format!("@{mention} — outside the workspace, so not brought along");
	}
	match fs::symlink_metadata(&full) {
		Err(_) => format!("@{mention} — not found in the workspace"),
		Ok(meta) if meta.is_dir() => list_dir(&full, mention),
		Ok(_) => attach_file(&full, mention, budget),
	}
}

fn attach_file(full: &Path, mention: &str, budget: &mut usize) -> String {
	let Ok(bytes) = fs::read(full) else {
		return format!("@{mention} — could not be read; try read_file");
	};
	if has_nul_byte(&bytes) {
		return format!(
			"@{mention} — a binary file of {} bytes; it is not text",
			bytes.len()
		);
	}
	if bytes.len() > FILE_CAP || bytes.len() > *budget {
		return format!(
			"@{mention} — {} bytes, too much to bring along; read it with read_file",
			bytes.len()
		);
	}
	*budget -= bytes.len();
	let content = String::from_utf8_lossy(&bytes);
	let lines = content.lines().count();
	if lines == 0 {
		return format!("@{mention} — an empty file");
	}
	let line_or_lines = if lines == 1 { "line" } else { "lines" };
	format!(
		"@{mention} — {lines} {line_or_lines}:\n--- begin {mention} ---\n{content}--- end {mention} ---"
	)
}

fn list_dir(full: &Path, mention: &str) -> String {
	let mut names: Vec<(String, bool)> = fs::read_dir(full)
		.map(|children| {
			children
				.flatten()
				.filter_map(|child| {
					let name = child.file_name().to_str()?.to_string();
					let shown = child.file_type().is_ok_and(|kind| kind.is_dir());
					Some((name, shown))
				})
				.collect()
		})
		.unwrap_or_default();
	names.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
	let total = names.len();
	names.truncate(DIR_LISTING);
	let mut out = format!("@{mention} — a directory:");
	for (idx, (name, is_dir)) in names.iter().enumerate() {
		if idx > 0 {
			out.push(',');
		}
		out.push(' ');
		out.push_str(name);
		if *is_dir {
			out.push('/');
		}
	}
	let more = total - names.len();
	if more > 0 {
		out.push_str(&format!(" … and {more} more"));
	}
	out
}

/// A prompt that begins with `$ ` is a shell command of the user's own: the command, and the
/// rest of the text as what they want made of it.
pub(crate) fn split_own_shell(prompt: &str) -> Option<(String, String)> {
	let after = prompt.strip_prefix("$ ")?;
	let (first, rest) = after.split_once('\n').unwrap_or((after, ""));
	let command = first.trim();
	if command.is_empty() {
		return None;
	}
	Some((command.to_string(), rest.trim().to_string()))
}

/// What a `$` run leaves for the model: it comes in front of the next prompt.
pub(crate) fn shell_preamble(runs: &[String]) -> String {
	if runs.is_empty() {
		return String::new();
	}
	let mut out = String::from(
		"Before this prompt I ran these commands in the shell myself, oldest first. They have \
		been run already:\n\n",
	);
	for run in runs {
		out.push_str(run);
		out.push_str("\n\n");
	}
	out
}

#[cfg(test)]
mod tests;
