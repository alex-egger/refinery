//! Regex content search tool (`grep`) returning `file:LINE#HASH|text` anchors.

use crate::loop_v1::paths::CanonicalizeExt;
use core::result::Result;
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
	grep_with_options(
		pattern,
		path,
		glob,
		context,
		case_insensitive,
		files_only,
		max_matches,
		compact.unwrap_or(false),
	)
}

#[allow(dead_code)] // compatibility entry point for in-crate harness callers
/// Backward-compatible entry point (no compact mode) retained for in-crate harness callers.
pub fn grep(
	pattern: String,
	path: Option<String>,
	glob: Option<String>,
	context: Option<usize>,
	case_insensitive: Option<bool>,
	files_only: Option<bool>,
	max_matches: Option<usize>,
) -> Result<String, ToolExecutionError> {
	grep_with_options(
		pattern,
		path,
		glob,
		context,
		case_insensitive,
		files_only,
		max_matches,
		false,
	)
}

/// Alias keeping the generated `Grep` tool name stable for tool registration.
pub use self::GrepCompact as Grep;

#[allow(
	clippy::too_many_arguments,
	reason = "internal grep helper accepting all tool options"
)]
fn grep_with_options(
	pattern: String,
	path: Option<String>,
	glob: Option<String>,
	context: Option<usize>,
	case_insensitive: Option<bool>,
	files_only: Option<bool>,
	max_matches: Option<usize>,
	compact: bool,
) -> Result<String, ToolExecutionError> {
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
mod tests {
	use super::*;

	#[test]
	fn file_grouped_context_windows_and_files_only_mode() {
		let regex = Regex::new("TARGET").unwrap();
		let mut collector = GrepCollector {
			regex: &regex,
			glob: None,
			context: 1,
			files_only: false,
			compact: false,
			limit: 10,
			match_count: 0,
			file_count: 0,
			truncated: false,
			output_lines: Vec::new(),
			matched_indices: Vec::new(),
			visited_dirs: HashSet::new(),
		};

		let text = "line1\nTARGET_A\nmiddle\nTARGET_B\nline5\ngap_line\nline7\nTARGET_C\n";
		collector.collect_text_matches("src/demo.rs", text);

		assert_eq!(collector.match_count, 3);
		assert_eq!(collector.file_count, 1);
		assert_eq!(collector.output_lines[0], "src/demo.rs:");
		assert_eq!(
			collector.output_lines.iter().filter(|l| *l == "--").count(),
			1
		);
		assert!(
			collector
				.output_lines
				.iter()
				.any(|l| l.starts_with("2#") && l.contains("|TARGET_A"))
		);
		assert!(
			collector
				.output_lines
				.iter()
				.any(|l| l.starts_with("3#") && l.contains(":middle"))
		);

		let mut files_only = GrepCollector {
			regex: &regex,
			glob: None,
			context: 0,
			files_only: true,
			compact: false,
			limit: 10,
			match_count: 0,
			file_count: 0,
			truncated: false,
			output_lines: Vec::new(),
			matched_indices: Vec::new(),
			visited_dirs: HashSet::new(),
		};
		files_only.collect_text_matches("src/demo.rs", text);
		// One filename (and one counted match) per matching file.
		assert_eq!(files_only.output_lines, vec!["src/demo.rs"]);
		assert_eq!(files_only.match_count, 1);
		assert_eq!(files_only.file_count, 1);
	}

	#[test]
	fn multiline_anchor_matching_and_bailout() {
		let regex = RegexBuilder::new("^line").multi_line(true).build().unwrap();
		let mut collector = GrepCollector {
			regex: &regex,
			glob: None,
			context: 0,
			files_only: false,
			compact: false,
			limit: 10,
			match_count: 0,
			file_count: 0,
			truncated: false,
			output_lines: Vec::new(),
			matched_indices: Vec::new(),
			visited_dirs: HashSet::new(),
		};
		let text = "line1\nother\nline3\n";
		collector.collect_text_matches("test.txt", text);
		assert_eq!(collector.match_count, 2);

		// Non-matching text bail out cleanly
		collector.collect_text_matches("nomatch.txt", "abc\ndef\n");
		assert_eq!(collector.match_count, 2);
	}

	fn test_collector(
		regex: &Regex,
		context: usize,
		files_only: bool,
		limit: usize,
	) -> GrepCollector<'_> {
		GrepCollector {
			regex,
			glob: None,
			context,
			files_only,
			compact: false,
			limit,
			match_count: 0,
			file_count: 0,
			truncated: false,
			output_lines: Vec::new(),
			matched_indices: Vec::new(),
			visited_dirs: HashSet::new(),
		}
	}

	fn anchored_matches(output_lines: &[String]) -> Vec<String> {
		output_lines
			.iter()
			.filter(|line| line.contains('|'))
			.cloned()
			.collect()
	}

	#[test]
	fn context_zero_streams_identical_anchors_and_snippets() {
		let regex = RegexBuilder::new("TARGET")
			.multi_line(true)
			.build()
			.unwrap();
		let text = "start\r\nTARGET_ONE\r\nmiddle\r\nTARGET_TWO\r\n\r\nTARGET_THREE";

		let mut streaming = test_collector(&regex, 0, false, 50);
		streaming.collect_text_matches("src/streaming.rs", text);

		let mut contexted = test_collector(&regex, 1, false, 50);
		contexted.collect_text_matches("src/streaming.rs", text);

		let expected = vec![
			"src/streaming.rs:".to_string(),
			format!("2#{}|TARGET_ONE", line_hash("TARGET_ONE")),
			format!("4#{}|TARGET_TWO", line_hash("TARGET_TWO")),
			format!("6#{}|TARGET_THREE", line_hash("TARGET_THREE")),
		];
		assert_eq!(streaming.output_lines, expected);
		assert_eq!(streaming.match_count, 3);
		assert_eq!(streaming.file_count, 1);
		assert!(!streaming.truncated);

		assert_eq!(contexted.output_lines[0], "src/streaming.rs:");
		assert_eq!(
			anchored_matches(&contexted.output_lines),
			expected[1..].to_vec()
		);
		assert!(
			contexted
				.output_lines
				.iter()
				.any(|line| line.contains(":middle"))
		);
		assert_eq!(contexted.match_count, streaming.match_count);
		assert_eq!(contexted.file_count, streaming.file_count);
	}

	#[test]
	fn context_zero_truncation_and_no_match_files() {
		let regex = RegexBuilder::new("TARGET")
			.multi_line(true)
			.build()
			.unwrap();
		let text = "TARGET_ONE\nTARGET_TWO\nx\nTARGET_THREE\n";

		let mut streaming = test_collector(&regex, 0, false, 2);
		streaming.collect_text_matches("clean.rs", "no hits here\n");
		assert!(streaming.output_lines.is_empty());
		assert_eq!(streaming.file_count, 0);
		streaming.collect_text_matches("hits.rs", text);

		let mut contexted = test_collector(&regex, 1, false, 2);
		contexted.collect_text_matches("clean.rs", "no hits here\n");
		contexted.collect_text_matches("hits.rs", text);

		let expected = vec![
			"hits.rs:".to_string(),
			format!("1#{}|TARGET_ONE", line_hash("TARGET_ONE")),
			format!("2#{}|TARGET_TWO", line_hash("TARGET_TWO")),
		];
		assert_eq!(streaming.output_lines, expected);
		assert_eq!(streaming.match_count, 2);
		assert_eq!(streaming.file_count, 1);
		assert!(streaming.truncated);
		assert_eq!(
			anchored_matches(&contexted.output_lines),
			expected[1..].to_vec()
		);
		assert_eq!(contexted.match_count, 2);
		assert!(contexted.truncated);

		// Once the limit is exhausted, never emit a file header for later hits.
		streaming.collect_text_matches("late.rs", "TARGET_LATE\n");
		assert_eq!(streaming.file_count, 1);
		assert_eq!(streaming.output_lines, expected);
	}

	#[test]
	fn files_only_stops_at_first_match_and_respects_limit() {
		let regex = RegexBuilder::new("TARGET")
			.multi_line(true)
			.build()
			.unwrap();
		let mut files_only = test_collector(&regex, 0, true, 2);

		files_only.collect_text_matches("empty.rs", "no hits\n");
		assert!(files_only.output_lines.is_empty());
		files_only.collect_text_matches("a.rs", "TARGET_1\nTARGET_2\nTARGET_3\n");
		files_only.collect_text_matches("b.rs", "before\r\nTARGET_B\r\nTARGET_B2\r\n");
		assert_eq!(files_only.output_lines, vec!["a.rs", "b.rs"]);
		assert_eq!(files_only.match_count, 2); // one hit counted per file
		assert_eq!(files_only.file_count, 2);
		assert!(!files_only.truncated);

		files_only.collect_text_matches("c.rs", "TARGET_C\n");
		assert_eq!(files_only.output_lines, vec!["a.rs", "b.rs"]);
		assert_eq!(files_only.match_count, 2);
		assert_eq!(files_only.file_count, 2);
		assert!(files_only.truncated);
	}

	#[test]
	fn context_zero_truncates_long_snippets_like_context_mode() {
		let regex = Regex::new("TARGET_LONG").unwrap();
		let long = format!("TARGET_LONG{}", "x".repeat(MAX_GREP_LINE_CHARS));
		let text = format!("{long}\n");

		let mut streaming = test_collector(&regex, 0, false, 10);
		let mut contexted = test_collector(&regex, 1, false, 10);
		streaming.collect_text_matches("long.txt", &text);
		contexted.collect_text_matches("long.txt", &text);

		let expected = format!("1#{}|{}...", line_hash(&long), &long[..MAX_GREP_LINE_CHARS]);
		assert_eq!(
			streaming.output_lines,
			vec!["long.txt:".to_string(), expected.clone()]
		);
		assert_eq!(anchored_matches(&contexted.output_lines), vec![expected]);
	}

	#[test]
	fn streamed_lines_match_split_file_lines_semantics() {
		for text in [
			"a",
			"a\n",
			"a\r\n",
			"a\n\n",
			"a\r\n\r\n",
			"\n",
			"\r\n",
			"a\rb\nc\r\n",
		] {
			assert_eq!(
				iter_file_lines(text).collect::<Vec<_>>(),
				split_file_lines(text).lines,
				"text: {text:?}"
			);
		}

		// Empty text has no lines even for a pattern that matches everything.
		let regex = Regex::new(".*").unwrap();
		let mut streaming = test_collector(&regex, 0, false, 10);
		streaming.collect_text_matches("empty.txt", "");
		assert!(streaming.output_lines.is_empty());
		assert_eq!(streaming.match_count, 0);
		assert_eq!(streaming.file_count, 0);
	}

	#[test]
	fn compact_mode_emits_only_path_hash_anchors_and_shrinks_output() {
		let regex = RegexBuilder::new("TARGET")
			.multi_line(true)
			.build()
			.unwrap();
		let text = (1..=60)
			.map(|n| {
				if n % 10 == 0 {
					format!("TARGET_{n}")
				} else {
					format!("filler line {n}")
				}
			})
			.collect::<Vec<_>>()
			.join("\n");

		let mut normal = test_collector(&regex, 2, false, 50);
		normal.collect_text_matches("src/hits.rs", &text);
		let mut compact = GrepCollector {
			regex: &regex,
			glob: None,
			context: 2,
			files_only: false,
			compact: true,
			limit: 50,
			match_count: 0,
			file_count: 0,
			truncated: false,
			output_lines: Vec::new(),
			matched_indices: Vec::new(),
			visited_dirs: HashSet::new(),
		};
		compact.collect_text_matches("src/hits.rs", &text);

		assert_eq!(compact.match_count, normal.match_count);
		assert_eq!(compact.output_lines.len(), 6);
		for line in &compact.output_lines {
			let (path, rest) = line.split_once(':').unwrap();
			assert_eq!(path, "src/hits.rs");
			let (num, hash) = rest.split_once('#').unwrap();
			assert_eq!(num.parse::<usize>().unwrap() % 10, 0);
			assert_eq!(hash.len(), 2);
			assert!(!line.contains('|'));
		}
		let normal_bytes: usize = normal.output_lines.iter().map(|l| l.len() + 1).sum();
		let compact_bytes: usize = compact.output_lines.iter().map(|l| l.len() + 1).sum();
		println!("grep compact reduction: normal={normal_bytes}B compact={compact_bytes}B");
		assert!(compact_bytes * 3 < normal_bytes);
	}

	#[test]
	fn matched_indices_once_keeps_context_modes_in_parity() {
		let regex = RegexBuilder::new("TARGET")
			.multi_line(true)
			.build()
			.unwrap();
		let text = "TARGET_1\nmiddle\nTARGET_2\nx\ny\nTARGET_3\n";
		for limit in [50, 2] {
			let mut flat = test_collector(&regex, 0, false, limit);
			flat.collect_text_matches("a.rs", text);
			let mut windowed = test_collector(&regex, 3, false, limit);
			windowed.collect_text_matches("a.rs", text);
			assert_eq!(flat.match_count, windowed.match_count, "limit={limit}");
			assert_eq!(flat.truncated, windowed.truncated, "limit={limit}");
			assert_eq!(
				anchored_matches(&flat.output_lines),
				anchored_matches(&windowed.output_lines),
				"limit={limit}"
			);
		}
	}
}
