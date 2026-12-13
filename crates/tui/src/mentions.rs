//! `@path` in a prompt, as the composer completes it: the index of the workspace it offers names
//! from, and the grammar of a mention, by which what the model reads is found as well.

use std::{
	fs,
	path::{Path, PathBuf},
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathEntry {
	/// Relative to the workspace, `/` between the parts, and nothing at the end.
	pub path: String,
	pub dir: bool,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct PathIndex {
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
pub fn mentions(prompt: &str) -> Vec<String> {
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

#[cfg(test)]
mod tests;
