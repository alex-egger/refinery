//! Regex content search tool (`grep`) returning `file:LINE#HASH|text` anchors.

use core::result::Result;
use refinery_base::paths::CanonicalizeExt;
use std::{
	collections::HashSet,
	fs,
	path::{Path, PathBuf},
};

use regex::{Regex, RegexBuilder};
use rig::tool::ToolExecutionError;

use super::workspace::{
	GlobMatcher, IGNORED_DIRS, MAX_TOOL_FILE_BYTES, display_relative, has_nul_byte,
	is_secret_path, line_hash, read_bounded_bytes, resolve_workspace_path, split_file_lines,
	workspace_root,
};

const DEFAULT_GREP_MAX_MATCHES: usize = 50;
const MAX_GREP_MATCHES_CAP: usize = 200;
const MAX_GREP_CONTEXT_CAP: usize = 10;
const MAX_GREP_LINE_CHARS: usize = 200;

/// Search workspace UTF-8 text files using a regular expression and return `file:LINE#HASH|text` matches.
#[rig::rig_tool(
	name = "grep",
	description = "Regex search across workspace files returning 'file:LINE#HASH|match' anchors; opt-in compact mode emits only 'path:LINE#HASH' anchors for read_file follow-up.",
	params(
		pattern = "Regex pattern to search for",
		path = "Workspace file or directory scope (default: '.')",
		glob = "Optional file glob filter (e.g. '*.rs')",
		context = "Surrounding context lines 0..=10 (default: 0; ignored in compact mode)",
		case_insensitive = "Case-insensitive flag (default: false)",
		files_only = "Return only matching filenames (default: false)",
		max_matches = "Max matches 1..=200 (default: 50)",
		compact = "Emit only 'path:LINE#HASH' anchors with no snippet or context, ideal for read_file/patch_lines follow-up (default: false)"
	)
)]
// Each parameter here is one field of the tool's JSON schema, named individually by the
// tool(params(...)) attribute above. A context struct would collapse that schema into a
// single object and change the wire contract, so the width is the schema.
#[allow(clippy::too_many_arguments, reason = "rig tool schema parameters")]
pub fn grep_compact(
	pattern: String,
	path: Option<String>,
	glob: Option<String>,
	context: Option<usize>,
	case_insensitive: Option<bool>,
	files_only: Option<bool>,
	max_matches: Option<usize>,
	compact: Option<bool>,
) -> Result<String, ToolExecutionError> {
	grep_with_options(GrepOptions {
		pattern,
		path,
		glob,
		context,
		case_insensitive,
		files_only,
		max_matches,
		compact: compact.unwrap_or(false),
	})
}

/// The entry point without the compact mode, for the workflow tests.
#[cfg(test)]
pub fn grep(
	pattern: String,
	path: Option<String>,
	glob: Option<String>,
	context: Option<usize>,
	case_insensitive: Option<bool>,
	files_only: Option<bool>,
	max_matches: Option<usize>,
) -> Result<String, ToolExecutionError> {
	grep_with_options(GrepOptions {
		pattern,
		path,
		glob,
		context,
		case_insensitive,
		files_only,
		max_matches,
		compact: false,
	})
}

/// Alias keeping the generated `Grep` tool name stable for tool registration.
pub use self::GrepCompact as Grep;

/// Every option a grep run takes, as the tool schema offers them.
struct GrepOptions {
	pattern: String,
	path: Option<String>,
	glob: Option<String>,
	context: Option<usize>,
	case_insensitive: Option<bool>,
	files_only: Option<bool>,
	max_matches: Option<usize>,
	compact: bool,
}

fn grep_with_options(options: GrepOptions) -> Result<String, ToolExecutionError> {
	let GrepOptions {
		pattern,
		path,
		glob,
		context,
		case_insensitive,
		files_only,
		max_matches,
		compact,
	} = options;
	if pattern.is_empty() {
		return Err(ToolExecutionError::other("`pattern` must not be empty"));
	}

	let regex = RegexBuilder::new(&pattern)
		.case_insensitive(case_insensitive.unwrap_or(false))
		.multi_line(true)
		.build()
		.map_err(|e| ToolExecutionError::other(format!("invalid regex '{pattern}': {e}")))?;

	let glob_matcher = match glob.as_deref() {
		Some(g) if !g.trim().is_empty() => Some(GlobMatcher::new(g)?),
		_ => None,
	};

	let root = resolve_workspace_path(path.as_deref().unwrap_or("."))?;
	let ctx_lines = if compact {
		0
	} else {
		context.unwrap_or(0).min(MAX_GREP_CONTEXT_CAP)
	};
	let limit = max_matches
		.unwrap_or(DEFAULT_GREP_MAX_MATCHES)
		.clamp(1, MAX_GREP_MATCHES_CAP);

	let mut state = GrepCollector {
		regex: &regex,
		glob: glob_matcher.as_ref(),
		context: ctx_lines,
		compact,
		files_only: files_only.unwrap_or(false),
		limit,
		match_count: 0,
		file_count: 0,
		truncated: false,
		output_lines: Vec::new(),
		matched_indices: Vec::new(),
		visited_dirs: HashSet::new(),
	};

	if root.is_file() {
		state.search_file(&root, true);
	} else if root.is_dir() {
		if let Ok(canon) = root.canonicalize_plain() {
			state.visited_dirs.insert(canon);
		}
		state.walk_dir(&root)?;
	} else {
		return Err(ToolExecutionError::other(format!(
			"'{}' does not exist",
			display_relative(&root)
		)));
	}

	let scope = display_relative(&root);
	let trunc_note = if state.truncated {
		format!(" [truncated at {limit}]")
	} else {
		String::new()
	};
	let match_noun = if state.match_count == 1 {
		"match"
	} else {
		"matches"
	};
	let file_noun = if state.file_count == 1 {
		"file"
	} else {
		"files"
	};
	let header = format!(
		"grep: {} {match_noun} across {} {file_noun} in {scope}{trunc_note}",
		state.match_count, state.file_count
	);
	if state.output_lines.is_empty() {
		Ok(header)
	} else {
		Ok(format!("{header}\n{}", state.output_lines.join("\n")))
	}
}

struct GrepCollector<'a> {
	regex: &'a Regex,
	glob: Option<&'a GlobMatcher>,
	context: usize,
	files_only: bool,
	compact: bool,
	limit: usize,
	match_count: usize,
	file_count: usize,
	truncated: bool,
	output_lines: Vec<String>,
	/// Reused scratch buffer: matched line indices are collected once for compact/context modes.
	matched_indices: Vec<usize>,
	visited_dirs: HashSet<PathBuf>,
}

impl GrepCollector<'_> {
	fn walk_dir(&mut self, dir: &Path) -> Result<(), ToolExecutionError> {
		let mut entries: Vec<_> = fs::read_dir(dir)
			.map_err(|e| ToolExecutionError::other(e.to_string()))?
			.filter_map(Result::ok)
			.collect();

		entries.sort_by_key(|e| e.file_name());

		for entry in entries {
			if self.truncated {
				return Ok(());
			}

			let entry_path = entry.path();
			let name = entry.file_name();
			let name_str = name.to_string_lossy();

			let Ok(ft) = entry.file_type() else {
				continue;
			};

			let target_path = if ft.is_symlink() {
				let Ok(canon) = entry_path.canonicalize_plain() else {
					continue;
				};
				if !canon.starts_with(workspace_root()) {
					continue;
				}
				canon
			} else {
				entry_path.clone()
			};

			if target_path.is_dir() {
				if IGNORED_DIRS.contains(&name_str.as_ref()) {
					continue;
				}
				let Ok(canon_dir) = target_path.canonicalize_plain() else {
					continue;
				};
				if !self.visited_dirs.insert(canon_dir) {
					continue;
				}
				self.walk_dir(&entry_path)?;
			} else if target_path.is_file() {
				self.search_file(&entry_path, false);
			}
		}

		Ok(())
	}

	fn search_file(&mut self, file_path: &Path, explicit_file: bool) {
		if is_secret_path(file_path) {
			return;
		}
		let rel = display_relative(file_path);
		if !explicit_file && let Some(glob) = self.glob {
			let file_name = file_path
				.file_name()
				.and_then(|n| n.to_str())
				.unwrap_or_default();
			if !glob.is_match(&rel, file_name) {
				return;
			}
		}

		let Ok(bytes) = read_bounded_bytes(file_path, MAX_TOOL_FILE_BYTES) else {
			return;
		};
		if has_nul_byte(&bytes) {
			return;
		}
		let Ok(text) = std::str::from_utf8(&bytes) else {
			return;
		};

		self.collect_text_matches(&rel, text);
	}

	fn collect_text_matches(&mut self, rel: &str, text: &str) {
		let regex = self.regex;
		if !regex.is_match(text) {
			return;
		}
		// `split_file_lines` yields no lines at all for empty input; preserve that.
		if text.is_empty() {
			return;
		}

		if self.files_only {
			if self.file_count >= self.limit {
				self.truncated = true;
				return;
			}
			for line in iter_file_lines(text) {
				if regex.is_match(line) {
					// One entry (and one counted match) per file: stop at the first hit.
					self.match_count += 1;
					self.file_count += 1;
					self.output_lines.push(rel.to_string());
					return;
				}
			}
			return;
		}

		// Compact and context>0 modes both need matched line indices: collect them exactly
		// once via the lazy iterator, then render from those indices (no redundant regex pass).
		if self.compact || self.context > 0 {
			self.matched_indices.clear();
			for (idx, line) in iter_file_lines(text).enumerate() {
				if regex.is_match(line) {
					if self.match_count >= self.limit {
						self.truncated = true;
						break;
					}
					self.match_count += 1;
					self.matched_indices.push(idx);
				}
			}
			if self.matched_indices.is_empty() {
				return;
			}
			self.file_count += 1;

			if self.compact {
				// Path:LINE#HASH anchors only — no snippets, context, or separators.
				let split = split_file_lines(text);
				for &idx in &self.matched_indices {
					if let Some(&line) = split.lines.get(idx) {
						self.output_lines.push(format!(
							"{}:{}#{}",
							rel,
							idx + 1,
							line_hash(line)
						));
					}
				}
				return;
			}

			let split = split_file_lines(text);
			self.output_lines.push(format!("{rel}:"));
			let last_line_idx = split.lines.len() - 1;
			let mut windows: Vec<(usize, usize)> = Vec::new();
			for &m_idx in &self.matched_indices {
				let lo = m_idx.saturating_sub(self.context);
				let hi = (m_idx + self.context).min(last_line_idx);
				if let Some(prev) = windows.last_mut()
					&& lo <= prev.1 + 1
				{
					prev.1 = prev.1.max(hi);
				} else {
					windows.push((lo, hi));
				}
			}
			for (w_pos, (lo, hi)) in windows.into_iter().enumerate() {
				if w_pos > 0 {
					self.output_lines.push("--".to_string());
				}
				for (idx, &line) in split.lines.iter().enumerate().take(hi + 1).skip(lo) {
					let hash = line_hash(line);
					let sep = if self.matched_indices.binary_search(&idx).is_ok() {
						'|'
					} else {
						':'
					};
					let snippet = truncate_grep_line(line);
					self.output_lines
						.push(format!("{}#{hash}{sep}{snippet}", idx + 1));
				}
			}
			return;
		}

		// context == 0, non-compact: stream anchors without allocating line vectors.
		let mut file_header_written = false;
		for (idx, line) in iter_file_lines(text).enumerate() {
			if !regex.is_match(line) {
				continue;
			}
			if self.match_count >= self.limit {
				self.truncated = true;
				break;
			}
			if !file_header_written {
				self.file_count += 1;
				self.output_lines.push(format!("{rel}:"));
				file_header_written = true;
			}
			self.match_count += 1;
			let hash = line_hash(line);
			let snippet = truncate_grep_line(line);
			self.output_lines
				.push(format!("{}#{hash}|{snippet}", idx + 1));
		}
	}
}

/// Lazily yield the same logical lines as `split_file_lines`, without allocating a `Vec<&str>`.
fn iter_file_lines<'a>(text: &'a str) -> impl Iterator<Item = &'a str> + 'a {
	let trimmed = text
		.strip_suffix("\r\n")
		.or_else(|| text.strip_suffix('\n'))
		.unwrap_or(text);
	trimmed
		.split('\n')
		.map(|line| line.strip_suffix('\r').unwrap_or(line))
}

fn truncate_grep_line(line: &str) -> String {
	match line.char_indices().nth(MAX_GREP_LINE_CHARS) {
		Some((byte_idx, _)) => format!("{}...", &line[..byte_idx]),
		None => line.to_string(),
	}
}

#[cfg(test)]
mod tests;
