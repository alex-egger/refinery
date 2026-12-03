//! Workspace directory listing (`read_directory`) and surgical file reading (`read_file`).
//!
//! Submodules:
//! - [`ranges`]: Multi-span range parsing, multi-symbol lookup, and `LINE#HASH` formatting.

mod ranges;

use crate::loop_v1::paths::CanonicalizeExt;
pub use ranges::ReadFileArgs;
use ranges::format_read_file_response;

use core::result::Result;
use std::{
	collections::HashSet,
	fs,
	path::{Path, PathBuf},
};

use rig::tool::ToolExecutionError;
use serde_json::{Value, json};

use super::{
	outline::is_markdown_path,
	workspace::{
		IGNORED_DIRS, MAX_TOOL_FILE_BYTES, count_file_lines, display_relative, is_secret_path,
		read_bounded_utf8, resolve_workspace_path, workspace_root,
	},
};

const DEFAULT_DIR_MAX_DEPTH: usize = 2;
const MAX_DIR_DEPTH_CAP: usize = 8;
const MAX_DIR_ENTRIES_CAP: usize = 500;
/// Maximum file paths accepted by one `read_file` batch (`file` + `files`).
const MAX_READ_FILES: usize = 12;

/// List files and subdirectories inside a workspace directory as a compact indented tree.
#[rig::rig_tool(
	description = "List directory entries as an indented tree (skips VCS/build dirs by default).",
	params(
		dir = "Directory path (default: '.')",
		max_depth = "Recursion depth 1..=8 (default: 2)",
		include_ignored = "Include ignored build/VCS dirs (default: false)",
		compact = "Return compact overview with file/line counts (default: false)"
	)
)]
pub fn read_directory(
	dir: Option<String>,
	max_depth: Option<usize>,
	include_ignored: Option<bool>,
	compact: Option<bool>,
) -> Result<String, ToolExecutionError> {
	let raw = dir.as_deref().unwrap_or(".");
	let resolved = resolve_workspace_path(raw)?;

	if !resolved.is_dir() {
		return Err(ToolExecutionError::other(format!(
			"'{}' is not a directory",
			display_relative(&resolved)
		)));
	}

	let depth_limit = max_depth
		.unwrap_or(DEFAULT_DIR_MAX_DEPTH)
		.clamp(1, MAX_DIR_DEPTH_CAP);
	let show_ignored = include_ignored.unwrap_or(false);

	let mut entries = Vec::new();
	let mut truncated = false;
	let mut visited_dirs = HashSet::new();
	if let Ok(canon) = resolved.canonicalize_plain() {
		visited_dirs.insert(canon);
	}

	let is_compact = compact.unwrap_or(false);
	walk_directory(
		&resolved,
		1,
		depth_limit,
		show_ignored,
		is_compact,
		&mut visited_dirs,
		&mut entries,
		&mut truncated,
	)?;

	let rel_dir = display_relative(&resolved);
	let trunc_note = if truncated {
		format!(" [truncated at {MAX_DIR_ENTRIES_CAP}]")
	} else {
		String::new()
	};
	let header = format!(
		"dir: {rel_dir} (depth: {depth_limit}, {} entries){trunc_note}",
		entries.len()
	);

	if entries.is_empty() {
		Ok(format!("{header}\n(empty directory)"))
	} else {
		Ok(format!("{header}\n{}", entries.join("\n")))
	}
}

#[allow(clippy::too_many_arguments)]
fn walk_directory(
	dir: &Path,
	current_depth: usize,
	max_depth: usize,
	include_ignored: bool,
	compact: bool,
	visited_dirs: &mut HashSet<PathBuf>,
	entries: &mut Vec<String>,
	truncated: &mut bool,
) -> Result<(), ToolExecutionError> {
	let mut dir_entries: Vec<_> = fs::read_dir(dir)
		.map_err(|e| ToolExecutionError::other(e.to_string()))?
		.filter_map(Result::ok)
		.collect();

	dir_entries.sort_by_key(|e| e.file_name());

	for entry in dir_entries {
		if entries.len() >= MAX_DIR_ENTRIES_CAP {
			*truncated = true;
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

		let indent = "  ".repeat(current_depth.saturating_sub(1));
		if target_path.is_dir() {
			if !include_ignored && IGNORED_DIRS.contains(&name_str.as_ref()) {
				continue;
			}
			if compact && current_depth >= max_depth {
				let (f_count, l_count) = count_dir_files_and_lines(&target_path);
				if f_count > 0 {
					entries.push(format!("{indent}{name_str}/ ({f_count} files, {l_count}L)"));
				} else {
					entries.push(format!("{indent}{name_str}/"));
				}
				continue;
			}
			entries.push(format!("{indent}{name_str}/"));

			if current_depth < max_depth {
				let Ok(canon_dir) = target_path.canonicalize_plain() else {
					continue;
				};
				if !visited_dirs.insert(canon_dir) {
					continue;
				}
				walk_directory(
					&entry_path,
					current_depth + 1,
					max_depth,
					include_ignored,
					compact,
					visited_dirs,
					entries,
					truncated,
				)?;
				if *truncated {
					return Ok(());
				}
			}
		} else if target_path.is_file() {
			if is_secret_path(&target_path) {
				entries.push(format!("{indent}{name_str} (redacted secret)"));
			} else {
				let meta_suffix = describe_file_size(&target_path);
				entries.push(format!("{indent}{name_str} ({meta_suffix})"));
			}
		}
	}

	Ok(())
}
fn count_dir_files_and_lines(dir: &Path) -> (usize, usize) {
	let mut files = 0usize;
	let mut lines = 0usize;
	if let Ok(rd) = fs::read_dir(dir) {
		for entry in rd.flatten() {
			let Ok(ft) = entry.file_type() else {
				continue;
			};
			if ft.is_symlink() || !ft.is_file() {
				continue;
			}
			let p = entry.path();
			files += 1;
			if is_secret_path(&p) {
				continue;
			}
			if let Ok(text) = read_bounded_utf8(&p, 2 * 1024 * 1024) {
				lines += count_file_lines(&text);
			}
		}
	}
	(files, lines)
}

fn describe_file_size(path: &Path) -> String {
	let Ok(meta) = fs::metadata(path) else {
		return "?".to_string();
	};
	let len = meta.len();
	if len > 2 * 1024 * 1024 {
		return format!("{}KB", len / 1024);
	}
	match read_bounded_utf8(path, 2 * 1024 * 1024) {
		Ok(text) => format!("{}L", count_file_lines(&text)),
		Err(_) => format!("{len}B, bin"),
	}
}

/// Read UTF-8 workspace file(s) with `LINE#HASH|text` anchors via span, multi-range, tail, or multi-symbol lookup.
pub struct ReadFile;

impl rig::tool::Tool for ReadFile {
	const NAME: &'static str = "read_file";
	type Error = ToolExecutionError;
	type Args = ReadFileArgs;
	type Output = String;

	fn description(&self) -> String {
		"Read workspace file(s) as 'LINE#HASH|text'. Supports 'symbol', 'ranges', 'tail', and 'files' batching (max 12 files / 12 symbol queries; deduped and truncated with an explicit hint). Every file header carries a full-content `rev=<id>` for optimistic edit guards.".to_string()
	}

	fn parameters(&self) -> Value {
		json!({
			"type": "object",
			"properties": {
				"file": {
					"type": "string",
					"description": "File path to read"
				},
				"files": {
					"type": "array",
					"items": { "type": "string" },
					"description": "Batch list of file paths to read (max 12; deduped in first-seen order; excess paths are dropped with a truncation hint)"
				},
				"symbol": {
					"type": "string",
					"description": "Symbol name or comma-separated symbol names/headings to read (max 12 distinct queries; deduped; excess queries are dropped with a truncation hint)"
				},
				"symbols": {
					"type": "array",
					"items": { "type": "string" },
					"description": "Batch symbol names to read (max 12 distinct queries combined with `symbol`; deduped; excess queries are dropped with a truncation hint)"
				},
				"ranges": {
					"description": "Multi-span selector: '1-25, 90-115, -20'",
					"anyOf": [
						{ "type": "string" },
						{
							"type": "array",
							"items": {
								"type": "array",
								"items": { "type": "integer" },
								"minItems": 2,
								"maxItems": 2
							}
						}
					]
				},
				"start_line": {
					"type": "integer",
					"minimum": 1,
					"description": "Start line (default: 1)"
				},
				"end_line": {
					"type": "integer",
					"minimum": 1,
					"description": "End line (default: start_line + 79)"
				},
				"tail": {
					"type": "integer",
					"minimum": 1,
					"description": "Number of lines from EOF"
				}
			}
		})
	}

	async fn call(
		&self,
		_ctx: &mut rig::tool::ToolContext,
		args: Self::Args,
	) -> Result<Self::Output, Self::Error> {
		let (targets, requested) = collect_read_targets(&args)?;

		let mut outputs = Vec::with_capacity(targets.len());
		for target in &targets {
			let resolved = resolve_workspace_path(target)?;
			if resolved.is_dir() {
				return Err(ToolExecutionError::other(format!(
					"'{}' is a directory; use read_directory instead",
					display_relative(&resolved)
				)));
			}
			let raw = read_bounded_utf8(&resolved, MAX_TOOL_FILE_BYTES)
				.map_err(|e| ToolExecutionError::other(format!("{target}: {e}")))?;
			let is_md = is_markdown_path(&resolved);
			outputs.push(format_read_file_response(
				&display_relative(&resolved),
				&raw,
				is_md,
				&args,
			)?);
		}
		Ok(format!(
			"{}{}",
			outputs.join("\n\n"),
			read_files_truncation_hint(requested)
		))
	}
}

/// Build the deduplicated, first-seen-ordered target list and cap it at [`MAX_READ_FILES`].
/// Returns the kept targets plus the originally requested count (for the truncation hint).
fn collect_read_targets(
	args: &ReadFileArgs,
) -> Result<(Vec<String>, usize), ToolExecutionError> {
	let mut targets: Vec<String> = Vec::new();
	if let Some(f) = args
		.file
		.as_deref()
		.map(str::trim)
		.filter(|s| !s.is_empty())
	{
		targets.push(f.to_string());
	}
	if let Some(list) = &args.files {
		for item in list {
			let t = item.trim();
			if !t.is_empty() && !targets.iter().any(|x| x == t) {
				targets.push(t.to_string());
			}
		}
	}
	if targets.is_empty() {
		return Err(ToolExecutionError::other(
			"provide `file` or non-empty `files`",
		));
	}
	let requested = targets.len();
	targets.truncate(MAX_READ_FILES);
	Ok((targets, requested))
}

/// Explicit truncation hint appended when more than [`MAX_READ_FILES`] paths were requested.
fn read_files_truncation_hint(requested: usize) -> String {
	if requested > MAX_READ_FILES {
		format!(
			"\n\n[truncated at {MAX_READ_FILES} files: {requested} requested; narrow `files`]"
		)
	} else {
		String::new()
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn read_file_batch_is_deduped_ordered_and_capped_with_hint() {
		let files = (0..15).map(|n| format!("src/f{n}.rs")).collect::<Vec<_>>();
		let args = ReadFileArgs {
			file: Some("src/f0.rs".to_string()),
			files: Some(files.clone()),
			..Default::default()
		};
		let (targets, requested) = collect_read_targets(&args).unwrap();
		assert_eq!(requested, 15); // f0 appears in both `file` and `files`
		assert_eq!(targets.len(), MAX_READ_FILES);
		assert_eq!(targets[0], "src/f0.rs");
		assert_eq!(targets[1], "src/f1.rs");
		assert_eq!(targets.last().unwrap(), "src/f11.rs");
		let hint = read_files_truncation_hint(requested);
		assert!(hint.contains(&format!("truncated at {MAX_READ_FILES} files")));
		assert!(hint.contains("15 requested"));

		let small = ReadFileArgs {
			files: Some(vec![
				"src/b.rs".into(),
				" src/a.rs ".into(),
				"src/b.rs".into(),
			]),
			..Default::default()
		};
		let (kept, requested) = collect_read_targets(&small).unwrap();
		assert_eq!(kept, vec!["src/b.rs", "src/a.rs"]);
		assert_eq!(requested, 2);
		assert!(read_files_truncation_hint(requested).is_empty());
	}

	#[tokio::test]
	async fn read_file_batch_headers_include_each_files_full_content_revision() {
		use crate::loop_v1::tools::workspace::{WORKSPACE_ROOT, content_revision};
		use rig::tool::{Tool, ToolContext};
		use std::{
			fs,
			sync::atomic::{AtomicUsize, Ordering},
		};

		static NEXT_SANDBOX: AtomicUsize = AtomicUsize::new(1);
		let id = NEXT_SANDBOX.fetch_add(1, Ordering::Relaxed);
		let rel_dir = format!("target/tool_test_rev_read_{}_{}", std::process::id(), id);
		let abs_dir = WORKSPACE_ROOT.join(&rel_dir);
		fs::create_dir_all(&abs_dir).unwrap();

		let text_a = "alpha\nbeta\ngamma\n";
		let text_b = "one\ntwo\n";
		fs::write(abs_dir.join("a.txt"), text_a).unwrap();
		fs::write(abs_dir.join("b.txt"), text_b).unwrap();

		let args: ReadFileArgs = serde_json::from_value(json!({
			"files": [format!("{rel_dir}/a.txt"), format!("{rel_dir}/b.txt")],
			"ranges": "1-1"
		}))
		.unwrap();
		let mut ctx = ToolContext::default();
		let out = ReadFile.call(&mut ctx, args).await.unwrap();
		assert!(out.contains(&format!("rev={}", content_revision(text_a))));
		assert!(out.contains(&format!("rev={}", content_revision(text_b))));
		assert!(out.contains("lines 1 of 3"));
		assert!(out.contains("lines 1 of 2"));

		fs::remove_dir_all(&abs_dir).unwrap();
	}
}
