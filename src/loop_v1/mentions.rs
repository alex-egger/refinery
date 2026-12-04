//! `@path` in a prompt: the index the composer completes it from, and what the model reads.

use std::{
	fs,
	path::{Component, Path, PathBuf},
};

use crate::loop_v1::{
	paths::CanonicalizeExt,
	tools::workspace::{has_nul_byte, is_secret_path, workspace_root},
};

/// Directories the index does not go into: what a build or a package manager made is not what
/// a prompt points at. A hidden directory is left out wherever it is.
const SKIP_DIRS: &[&str] = &[
	"target",
	"node_modules",
	"dist",
	"build",
	"out",
	"__pycache__",
	"vendor",
];
const MAX_ENTRIES: usize = 30_000;
const MAX_DEPTH: usize = 16;
/// A file up to this size comes along with the prompt; a larger one is named for `read_file`.
const FILE_CAP: usize = 64 * 1024;
/// Everything a prompt brings along, at most.
const TOTAL_CAP: usize = 128 * 1024;
const DIR_LISTING: usize = 40;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PathEntry {
	/// Relative to the workspace, `/` between the parts, and nothing at the end.
	pub path: String,
	pub dir: bool,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct PathIndex {
	pub(crate) entries: Vec<PathEntry>,
}

impl PathIndex {
	/// Every file and directory under `root`, near ones first, as far as the caps allow.
	pub fn walk(root: &Path) -> Self {
		let mut entries = Vec::new();
		// The path is kept as it is written in a prompt, `/` between its parts, whatever the
		// system puts between them on disk.
		let mut queue: Vec<(PathBuf, String, usize)> =
			vec![(root.to_path_buf(), String::new(), 0)];
		while let Some((dir, relative, depth)) = queue.pop() {
			if depth > MAX_DEPTH || entries.len() >= MAX_ENTRIES {
				continue;
			}
			let Ok(children) = fs::read_dir(&dir) else {
				continue;
			};
			let mut level: Vec<(PathBuf, String, bool)> = Vec::new();
			for child in children.flatten() {
				let Some(name) = child.file_name().to_str().map(str::to_string) else {
					continue;
				};
				if name.starts_with('.') || SKIP_DIRS.contains(&name.as_str()) {
					continue;
				}
				let is_dir = child.file_type().is_ok_and(|kind| kind.is_dir());
				let path = if relative.is_empty() {
					name.clone()
				} else {
					format!("{relative}/{name}")
				};
				level.push((child.path(), path, is_dir));
			}
			level.sort_by(|a, b| {
				b.2.cmp(&a.2)
					.then_with(|| a.1.rsplit('/').next().cmp(&b.1.rsplit('/').next()))
					.then_with(|| a.1.cmp(&b.1))
			});
			for (path, relative, is_dir) in level {
				if entries.len() >= MAX_ENTRIES {
					break;
				}
				entries.push(PathEntry {
					path: relative.clone(),
					dir: is_dir,
				});
				if is_dir {
					queue.push((path, relative, depth + 1));
				}
			}
		}
		Self { entries }
	}

	/// What `@query` could be: the entries in the last directory it names whose names start
	/// with the rest of it, directories before files. A bare word also brings a file of that
	/// name from anywhere else in the workspace.
	pub fn complete(&self, query: &str, limit: usize) -> Vec<PathEntry> {
		let (parent, prefix) = match query.rsplit_once('/') {
			Some((dir, rest)) => (format!("{dir}/"), rest),
			None => (String::new(), query),
		};
		let mut out: Vec<PathEntry> = self
			.entries
			.iter()
			.filter(|entry| {
				entry.path.starts_with(&parent)
					&& !entry.path[parent.len()..].contains('/')
					&& starts_ignoring_case(&entry.path[parent.len()..], prefix)
			})
			.cloned()
			.collect();
		out.sort_by_key(|entry| !entry.dir);
		if out.len() < limit && !prefix.is_empty() && !query.contains('/') {
			out.extend(
				self.entries
					.iter()
					.filter(|entry| {
						!entry.dir
							&& !is_direct_child(&entry.path, &parent)
							&& entry
								.path
								.rsplit('/')
								.next()
								.is_some_and(|name| starts_ignoring_case(name, prefix))
					})
					.cloned(),
			);
		}
		out.truncate(limit);
		out
	}
}

/// Whether `path` sits directly under `parent`, a directory name that ends in `/`.
fn is_direct_child(path: &str, parent: &str) -> bool {
	path.starts_with(parent) && !path[parent.len()..].contains('/')
}

fn starts_ignoring_case(text: &str, prefix: &str) -> bool {
	text.len() >= prefix.len() && text[..prefix.len()].eq_ignore_ascii_case(prefix)
}

/// The `@` mentions in a prompt, in the order they come, each once.
pub(crate) fn mentions(prompt: &str) -> Vec<String> {
	let mut out: Vec<String> = Vec::new();
	for (at, _) in prompt.match_indices('@') {
		if !starts_a_word(prompt, at) {
			continue;
		}
		let mention: String = prompt[at + 1..]
			.chars()
			.take_while(|ch| is_path_char(*ch))
			.collect();
		if (!mention.is_empty() || mention.contains('/')) && !out.contains(&mention) {
			out.push(mention);
		}
	}
	out
}

pub(crate) fn starts_a_word(text: &str, at: usize) -> bool {
	text[..at]
		.chars()
		.next_back()
		.is_none_or(|ch| ch.is_whitespace() || matches!(ch, '(' | '`' | '"' | '\''))
}

pub(crate) fn is_path_char(ch: char) -> bool {
	ch.is_alphanumeric() || matches!(ch, '_' | '-' | '.' | '/')
}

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
mod tests {
	use super::*;

	fn entry(path: &str, dir: bool) -> PathEntry {
		PathEntry {
			path: path.to_string(),
			dir,
		}
	}

	fn index(paths: &[(&str, bool)]) -> PathIndex {
		PathIndex {
			entries: paths.iter().map(|(path, dir)| entry(path, *dir)).collect(),
		}
	}

	#[test]
	fn mentions_are_at_the_start_of_a_word_and_each_once() {
		assert_eq!(
			mentions("why does @src/turn.rs fail after @docs/ and @src/turn.rs? (see @x)"),
			vec![
				"src/turn.rs".to_string(),
				"docs/".to_string(),
				"x".to_string()
			]
		);
		assert!(mentions("mail me at a@b.com, or @@nope").is_empty());
		assert!(mentions("@").is_empty());
	}

	#[test]
	fn completion_starts_in_the_directory_named_and_then_anywhere() {
		let index = index(&[
			("docs", true),
			("src", true),
			("src/turn.rs", false),
			("src/tui", true),
			("src/tui/chrome.rs", false),
			("vendor_x.md", false),
		]);
		let paths = |query: &str| {
			index
				.complete(query, 8)
				.into_iter()
				.map(|entry| entry.path)
				.collect::<Vec<_>>()
		};
		assert_eq!(paths(""), ["docs", "src", "vendor_x.md"]);
		assert_eq!(paths("src/"), ["src/tui", "src/turn.rs"]);
		assert_eq!(paths("src/t"), ["src/tui", "src/turn.rs"]);
		assert_eq!(paths("sr"), ["src"]);
		assert_eq!(paths("chrome"), ["src/tui/chrome.rs"]);
		assert_eq!(paths("CHROME"), ["src/tui/chrome.rs"]);
		assert!(paths("src/nothing/").is_empty());
		assert_eq!(index.complete("", 1).len(), 1);
	}

	#[test]
	fn the_walk_skips_what_a_build_made_and_the_hidden() {
		let root = std::env::temp_dir().join(format!("refinery-walk-{}", std::process::id()));
		let _ = fs::remove_dir_all(&root);
		fs::create_dir_all(root.join("src/deep")).unwrap();
		fs::create_dir_all(root.join("target/debug")).unwrap();
		fs::create_dir_all(root.join(".git")).unwrap();
		fs::create_dir_all(root.join("node_modules/x")).unwrap();
		fs::write(root.join("README.md"), "hi").unwrap();
		fs::write(root.join("src/deep/main.rs"), "fn main() {}").unwrap();
		fs::write(root.join("target/debug/bin"), [0u8]).unwrap();

		let walked = PathIndex::walk(&root);
		let found: Vec<_> = walked
			.entries
			.iter()
			.map(|entry| (entry.path.as_str(), entry.dir))
			.collect();
		let _ = fs::remove_dir_all(&root);
		assert_eq!(
			found,
			vec![
				("src", true),
				("README.md", false),
				("src/deep", true),
				("src/deep/main.rs", false)
			]
		);
	}

	#[cfg(unix)]
	#[test]
	fn a_link_out_of_the_workspace_is_not_followed() {
		// Making a link needs privileges on Windows that a test runner does not have.
		let here = std::env::temp_dir().join(format!("refinery-link-{}", std::process::id()));
		let there =
			std::env::temp_dir().join(format!("refinery-outside-{}", std::process::id()));
		let _ = fs::remove_dir_all(&here);
		let _ = fs::remove_dir_all(&there);
		fs::create_dir_all(here.join("docs")).unwrap();
		fs::create_dir_all(&there).unwrap();
		fs::write(there.join("secret.md"), "not for a prompt").unwrap();
		std::os::unix::fs::symlink(there.join("secret.md"), here.join("docs/link.md"))
			.unwrap();

		let mut budget = TOTAL_CAP;
		let said = attach(&here, "docs/link.md", &mut budget);
		let _ = fs::remove_dir_all(&here);
		let _ = fs::remove_dir_all(&there);
		assert!(said.contains("outside the workspace"), "{said}");
		assert!(!said.contains("not for a prompt"), "{said}");
	}

	#[test]
	fn a_prompt_that_starts_with_a_dollar_and_a_space_is_a_command() {
		assert_eq!(
			split_own_shell("$ cargo test\nwhy does it fail?  "),
			Some(("cargo test".to_string(), "why does it fail?".to_string()))
		);
		assert_eq!(
			split_own_shell("$ ls   "),
			Some(("ls".to_string(), String::new()))
		);
		assert!(
			split_own_shell("  $ ls").is_none(),
			"it has to be the first thing typed"
		);
		assert!(split_own_shell("$100 is a lot").is_none());
		assert!(split_own_shell("$ ").is_none());
		assert!(split_own_shell("costs $5\n$ ls").is_none());
	}

	#[test]
	fn expansion_names_what_it_cannot_read_and_brings_the_rest() {
		let root =
			std::env::temp_dir().join(format!("refinery-expand-{}", std::process::id()));
		let _ = fs::remove_dir_all(&root);
		fs::create_dir_all(root.join("docs")).unwrap();
		fs::write(root.join("small.rs"), "fn a() {}\nfn b() {}\n").unwrap();
		fs::write(root.join("blob.bin"), [7u8, 0, 9]).unwrap();
		fs::write(root.join("docs/one.md"), "# one").unwrap();

		let mut budget = TOTAL_CAP;
		let small = attach_file(&root.join("small.rs"), "small.rs", &mut budget);
		assert!(small.starts_with(
			"@small.rs — 2 lines:\n--- begin small.rs ---\nfn a() {}\nfn b() {}\n--- end small.rs ---"
		));
		assert!(attach(&root, "blob.bin", &mut budget).contains("a binary file of 3 bytes"));
		assert!(attach(&root, "nope.rs", &mut budget).contains("not found in the workspace"));
		assert!(attach(&root, "docs", &mut budget).starts_with("@docs — a directory: one.md"));
		assert!(
			attach(&root, "../elsewhere", &mut budget).contains("relative to the workspace")
		);
		// A key stays out of a prompt, and a committed template of one does not.
		fs::write(root.join(".env.toml"), "personal = \"sk-not-a-real-key\"\n").unwrap();
		let kept = attach(&root, ".env.toml", &mut budget);
		assert!(kept.contains("holds credentials"), "{kept}");
		assert!(!kept.contains("sk-not"), "{kept}");
		fs::write(root.join(".env.example"), "personal = \"sk-your-key\"\n").unwrap();
		assert!(
			attach(&root, ".env.example", &mut budget).starts_with("@.env.example — 1 line:")
		);

		let mut tiny = 4;
		assert!(
			attach_file(&root.join("small.rs"), "small.rs", &mut tiny).contains("too much")
		);
		let _ = fs::remove_dir_all(&root);
	}

	#[test]
	fn shell_runs_come_in_front_of_the_next_prompt() {
		assert_eq!(shell_preamble(&[]), "");
		let preamble = shell_preamble(&["$ ls\nexit status: 0".to_string()]);
		assert!(preamble.starts_with("Before this prompt I ran these commands"));
		assert!(preamble.ends_with("$ ls\nexit status: 0\n\n"));
	}
}
