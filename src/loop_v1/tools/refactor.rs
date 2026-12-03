//! Identifier-aware, comment/string-safe multi-file rename tool (`refactor_rename`).
//!
//! Replaces occurrences across workspace files atomically, defaulting to word-boundary
//! matching and Rust `code_only` lexical filtering (skipping `//` comments, `/* ... */`
//! block comments, and string/raw-string/char literals), with optional inline `cargo check`.

use crate::loop_v1::paths::CanonicalizeExt;
use core::result::Result;
use std::{
	collections::HashSet,
	fs,
	path::{Path, PathBuf},
};

use rig::tool::ToolExecutionError;
use serde::Deserialize;
use serde_json::{Value, json};

use super::{
	cargo::{run_fmt_internal, run_inline_check},
	outline::{find_ident_offsets, is_ident_byte, rust_code_byte_ranges},
	workspace::{
		GlobMatcher, IGNORED_DIRS, MAX_TOOL_FILE_BYTES, active_task_scope,
		active_verify_tracker, atomic_write_file, display_relative,
		ensure_workspace_read_allowed, ensure_workspace_write_allowed, has_nul_byte,
		is_secret_path, read_bounded_bytes, resolve_workspace_path, workspace_root,
	},
};

#[derive(Debug, Clone, Deserialize)]
pub struct RefactorRenameArgs {
	pub find: String,
	pub replace: String,
	#[serde(default)]
	pub path: Option<String>,
	#[serde(default)]
	pub glob: Option<String>,
	#[serde(default)]
	pub word_boundary: Option<bool>,
	#[serde(default)]
	pub code_only: Option<bool>,
	#[serde(default)]
	pub dry_run: Option<bool>,
	#[serde(default)]
	pub verify: Option<String>,
}

/// Workspace-scoped identifier rename tool with Rust comment/string protection.
pub struct RefactorRename;

impl rig::tool::Tool for RefactorRename {
	const NAME: &'static str = "refactor_rename";
	type Error = ToolExecutionError;
	type Args = RefactorRenameArgs;
	type Output = String;

	fn description(&self) -> String {
		"Atomically rename an identifier across files (skipping Rust comments/strings by default). Supports verify: 'check'.".to_string()
	}

	fn parameters(&self) -> Value {
		json!({
			"type": "object",
			"required": ["find", "replace"],
			"properties": {
				"find": {
					"type": "string",
					"description": "Identifier or text to find"
				},
				"replace": {
					"type": "string",
					"description": "Replacement text"
				},
				"path": {
					"type": "string",
					"description": "Workspace scope (default: '.')"
				},
				"glob": {
					"type": "string",
					"description": "Optional file glob filter"
				},
				"word_boundary": {
					"type": "boolean",
					"description": "Require identifier boundaries (default: true)"
				},
				"code_only": {
					"type": "boolean",
					"description": "Skip comments and string literals in .rs files (default: true)"
				},
				"dry_run": {
					"type": "boolean",
					"description": "Preview without writing (default: false)"
				},
				"verify": {
					"type": "string",
					"enum": ["none", "check"],
					"description": "Post-rename check: 'check' runs fmt + check (default: 'none')"
				}
			}
		})
	}

	async fn call(
		&self,
		_ctx: &mut rig::tool::ToolContext,
		args: Self::Args,
	) -> Result<Self::Output, Self::Error> {
		refactor_rename_exec(args).await
	}
}

pub(super) async fn refactor_rename_exec(
	args: RefactorRenameArgs,
) -> Result<String, ToolExecutionError> {
	if args.find.is_empty() {
		return Err(ToolExecutionError::other("`find` must not be empty"));
	}
	if args.find == args.replace {
		return Err(ToolExecutionError::other(
			"`find` and `replace` are identical (no-op)",
		));
	}

	let verify_check = match args.verify.as_deref().map(str::trim) {
		None | Some("" | "none") => false,
		Some("check") => true,
		Some(other) => {
			return Err(ToolExecutionError::other(format!(
				"invalid `verify` mode '{other}' (expected 'none' or 'check')"
			)));
		}
	};

	let glob_matcher = match args
		.glob
		.as_deref()
		.map(str::trim)
		.filter(|s| !s.is_empty())
	{
		Some(g) => Some(GlobMatcher::new(g)?),
		None => None,
	};

	let f_bytes = args.find.as_bytes();
	let default_wb = is_ident_byte(f_bytes[0]) && is_ident_byte(f_bytes[f_bytes.len() - 1]);
	let use_word_boundary = args.word_boundary.unwrap_or(default_wb);
	let use_code_only = args.code_only.unwrap_or(true);
	let dry_run = args.dry_run.unwrap_or(false);

	let mut search_roots = Vec::new();
	let display_scope_root: PathBuf;
	if let Some(explicit_path) = args.path.as_deref() {
		let root = resolve_workspace_path(explicit_path)?;
		if let Some(scope) = active_task_scope() {
			let rel_root = display_relative(&root).replace('\\', "/");
			if !scope.overlaps_write_rel(&rel_root) {
				ensure_workspace_write_allowed(&root)?;
			}
		}
		display_scope_root = root.clone();
		search_roots.push(root);
	} else if let Some(scope) = active_task_scope()
		&& !scope.allows_read_rel(".")
		&& scope.has_explicit_owns()
	{
		let ws_root = workspace_root();
		display_scope_root = ws_root.clone();
		for owned in &scope.owns {
			let candidate = if owned == "." {
				ws_root.clone()
			} else {
				ws_root.join(owned)
			};
			if candidate.exists() {
				search_roots.push(candidate);
			}
		}
	} else {
		let root = resolve_workspace_path(".")?;
		display_scope_root = root.clone();
		search_roots.push(root);
	}

	let mut files = Vec::new();
	let mut visited = HashSet::new();
	for root in &search_roots {
		if root.is_file() {
			if !files.contains(root) {
				files.push(root.clone());
			}
		} else if root.is_dir() {
			if let Ok(canon) = root.canonicalize_plain()
				&& !visited.insert(canon)
			{
				continue;
			}
			walk_workspace_files(root, glob_matcher.as_ref(), &mut visited, &mut files)?;
		} else if args.path.is_some() {
			return Err(ToolExecutionError::other(format!(
				"'{}' does not exist",
				display_relative(root)
			)));
		}
	}

	struct PendingRewrite {
		abs_path: PathBuf,
		rel_path: String,
		new_content: String,
		count: usize,
	}

	let mut rewrites: Vec<PendingRewrite> = Vec::new();
	let mut total_occurrences = 0usize;

	for path in files {
		if is_secret_path(&path) || ensure_workspace_read_allowed(&path).is_err() {
			continue;
		}
		let Ok(bytes) = read_bounded_bytes(&path, MAX_TOOL_FILE_BYTES) else {
			continue;
		};
		if has_nul_byte(&bytes) {
			continue;
		}
		let Ok(raw) = String::from_utf8(bytes) else {
			continue;
		};
		if !raw.contains(&args.find) {
			continue;
		}

		let is_rs = path.extension().and_then(|s| s.to_str()) == Some("rs");
		let (updated, count) = replace_in_source(
			&raw,
			&args.find,
			&args.replace,
			use_word_boundary,
			use_code_only && is_rs,
		);
		if count > 0 {
			total_occurrences += count;
			rewrites.push(PendingRewrite {
				rel_path: display_relative(&path),
				abs_path: path,
				new_content: updated,
				count,
			});
		}
	}

	if rewrites.is_empty() {
		return Ok(format!(
			"refactor_rename: 0 matches for '{}' in {}",
			args.find,
			display_relative(&display_scope_root)
		));
	}

	for rw in &rewrites {
		ensure_workspace_write_allowed(&rw.abs_path)?;
	}

	let summary_lines: Vec<String> = rewrites
		.iter()
		.map(|r| format!("  {} ({}x)", r.rel_path, r.count))
		.collect();

	if dry_run {
		return Ok(format!(
			"[dry_run] would rename '{}' -> '{}' ({total_occurrences} occurrences across {} file(s)):\n{}",
			args.find,
			args.replace,
			rewrites.len(),
			summary_lines.join("\n")
		));
	}

	let mut latest_hint = None;
	for rw in &rewrites {
		atomic_write_file(&rw.abs_path, rw.new_content.as_bytes())?;
		if let Some(hint) = active_verify_tracker().record_mutation(&rw.rel_path) {
			latest_hint = Some(hint);
		}
	}

	let mut out = format!(
		"renamed '{}' -> '{}' ({total_occurrences} occurrences across {} file(s)):\n{}",
		args.find,
		args.replace,
		rewrites.len(),
		summary_lines.join("\n")
	);

	if verify_check {
		if let Some(fmt_err) = run_fmt_internal().await? {
			out.push_str(&format!("\ncargo fmt: failed\n{fmt_err}"));
		} else {
			let check_out = run_inline_check().await?;
			out.push_str(&format!("\n{check_out}"));
		}
	} else if let Some(hint) = latest_hint {
		out.push('\n');
		out.push_str(&hint);
	}

	Ok(out)
}

fn walk_workspace_files(
	dir: &Path,
	glob: Option<&GlobMatcher>,
	visited: &mut HashSet<PathBuf>,
	out: &mut Vec<PathBuf>,
) -> Result<(), ToolExecutionError> {
	let mut entries: Vec<_> = fs::read_dir(dir)
		.map_err(|e| ToolExecutionError::other(e.to_string()))?
		.filter_map(Result::ok)
		.collect();
	entries.sort_by_key(|e| e.file_name());

	for ent in entries {
		let ep = ent.path();
		let name_str = ent.file_name().to_string_lossy().into_owned();
		let Ok(ft) = ent.file_type() else {
			continue;
		};
		let target = if ft.is_symlink() {
			let Ok(canon) = ep.canonicalize_plain() else {
				continue;
			};
			if !canon.starts_with(workspace_root()) {
				continue;
			}
			canon
		} else {
			ep.clone()
		};

		if target.is_dir() {
			if IGNORED_DIRS.contains(&name_str.as_str()) {
				continue;
			}
			let Ok(canon_dir) = target.canonicalize_plain() else {
				continue;
			};
			if !visited.insert(canon_dir) {
				continue;
			}
			walk_workspace_files(&ep, glob, visited, out)?;
		} else if target.is_file() {
			if is_secret_path(&target) {
				continue;
			}
			if let Some(g) = glob {
				let rel = display_relative(&ep);
				if !g.is_match(&rel, &name_str) {
					continue;
				}
			}
			out.push(ep);
		}
	}
	Ok(())
}

pub(super) fn replace_in_source(
	raw: &str,
	find: &str,
	replace: &str,
	word_boundary: bool,
	rust_code_only: bool,
) -> (String, usize) {
	let allowed_ranges = if rust_code_only {
		rust_code_byte_ranges(raw)
	} else {
		vec![(0, raw.len())]
	};

	let mut match_spans: Vec<(usize, usize)> = Vec::new();
	let raw_bytes = raw.as_bytes();

	for (lo, hi) in allowed_ranges {
		let slice = &raw[lo..hi];
		if word_boundary {
			// Also verify boundaries against adjacent bytes in `raw` at slice edges!
			for rel in find_ident_offsets(slice, find) {
				let abs_start = lo + rel;
				let abs_end = abs_start + find.len();
				let prev_ok = abs_start == 0 || !is_ident_byte(raw_bytes[abs_start - 1]);
				let next_ok = abs_end >= raw_bytes.len() || !is_ident_byte(raw_bytes[abs_end]);
				if prev_ok && next_ok {
					match_spans.push((abs_start, abs_end));
				}
			}
		} else {
			let mut from = 0usize;
			while let Some(rel) = slice[from..].find(find) {
				let abs_start = lo + from + rel;
				let abs_end = abs_start + find.len();
				match_spans.push((abs_start, abs_end));
				from += rel + find.len();
			}
		}
	}

	if match_spans.is_empty() {
		return (String::new(), 0);
	}

	let mut out = String::with_capacity(raw.len());
	let mut cursor = 0usize;
	for &(s, e) in &match_spans {
		out.push_str(&raw[cursor..s]);
		out.push_str(replace);
		cursor = e;
	}
	out.push_str(&raw[cursor..]);
	(out, match_spans.len())
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn replaces_rust_identifiers_without_touching_comments_strings_or_subwords() {
		let src = "\
// old_name in comment
pub fn old_name(old_name_extra: &str) -> &'static str {
	let msg = \"old_name inside string\";
	let _ = old_name_extra;
	\"ok\"
}
fn caller() { old_name(\"x\"); }
";
		let (updated, count) = replace_in_source(src, "old_name", "new_name", true, true);
		assert_eq!(count, 2);
		assert!(updated.contains("// old_name in comment"));
		assert!(updated.contains("\"old_name inside string\""));
		assert!(updated.contains("old_name_extra: &str"));
		assert!(updated.contains("pub fn new_name("));
		assert!(updated.contains("fn caller() { new_name(\"x\"); }"));
	}
}
