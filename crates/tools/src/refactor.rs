//! Identifier-aware, comment/string-safe multi-file rename tool (`refactor_rename`).
//!
//! Replaces occurrences across workspace files atomically, defaulting to word-boundary
//! matching and Rust `code_only` lexical filtering (skipping `//` comments, `/* ... */`
//! block comments, and string/raw-string/char literals), with optional inline `cargo check`.
//!
//! Submodules:
//! - `options`: the arguments, checked and defaulted.
//! - `scope`: which roots to search, and the files under them.
//! - `plan`: what each file would become, and writing it out.

use core::result::Result;
use refinery_base::paths::CanonicalizeExt;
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
		GlobMatcher, IGNORED_DIRS, display_relative, ensure_workspace_write_allowed,
		is_secret_path, workspace_root,
	},
};

mod options;
mod plan;
mod scope;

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
		self.call_chain(args).await
	}
}

refinery_base::tool_chain!(RefactorRename, |self, args| refactor_rename_exec(args)
	.await);

pub(super) async fn refactor_rename_exec(
	args: RefactorRenameArgs,
) -> Result<String, ToolExecutionError> {
	let opts = options::read(&args)?;
	let (search_roots, display_scope_root) = scope::resolve(args.path.as_deref())?;
	let files = scope::collect(&search_roots, opts.glob.as_ref(), args.path.is_some())?;

	let rewrites = plan::rewrites(&files, &args, &opts);
	if rewrites.is_empty() {
		return Ok(format!(
			"refactor_rename: 0 matches for '{}' in {}",
			args.find,
			display_relative(&display_scope_root)
		));
	}
	// A dry run still refuses a scope it may not write to, so the preview matches what a real
	// run would do.
	for rw in &rewrites {
		ensure_workspace_write_allowed(&rw.abs_path)?;
	}

	let mut out = plan::headline(&args, &rewrites);
	if opts.dry_run {
		return Ok(format!("[dry_run] would {out}"));
	}

	let latest_hint = plan::write_all(&rewrites)?;
	if opts.verify_check {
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
mod tests;
