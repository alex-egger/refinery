//! Sandboxed scope loading: resolve `paths` or sweep the workspace root for `.rs` files,
//! honoring read scopes, ignored dirs, symlinks, and secret paths.

use std::{
	collections::HashSet,
	fs,
	path::{Path, PathBuf},
};

use rig::tool::ToolExecutionError;

use crate::loop_v1::paths::CanonicalizeExt;
use crate::loop_v1::tools::workspace::{
	IGNORED_DIRS, MAX_TOOL_FILE_BYTES, display_relative, ensure_workspace_read_allowed,
	is_secret_path, read_bounded_utf8, resolve_workspace_path, workspace_root,
};

use super::plan::LoadedFile;
use super::query::NormalizedQuery;

/// Maximum outline-parsed files participating in one plan.
const MAX_SCOPE_FILES: usize = 32;
/// Maximum candidate `.rs` files collected by a directory walk.
const MAX_WALK_FILES: usize = 300;
/// Maximum candidate `.rs` files examined during a walk before bailing out.
const MAX_WALK_SCAN: usize = 600;

pub(super) struct Scope {
	pub(super) loaded: Vec<LoadedFile>,
	pub(super) notes: Vec<String>,
}

/// Outline-derived declaration (own copy so the outline item type stays internal to `outline`).
pub(super) struct Decl {
	pub(super) full_start_line: usize,
	pub(super) start_line: usize,
	pub(super) end_line: usize,
	pub(super) depth: usize,
	pub(super) attr_start_line: Option<usize>,
	pub(super) signature: String,
}

// ── Scope loading (sandboxed, read-only) ─────────────────────────────────────

pub(super) fn load_scope(q: &NormalizedQuery) -> Result<Scope, ToolExecutionError> {
	let mut candidates: Vec<PathBuf> = Vec::new();
	let mut visited: HashSet<PathBuf> = HashSet::new();
	let mut notes: Vec<String> = Vec::new();
	let mut walk_truncated = false;
	let mut scanned = 0usize;

	if q.paths.is_empty() {
		// Symbol-driven query: require workspace-wide read access up front so a scoped subagent
		// cannot silently exfiltrate out-of-scope files through a broad symbol sweep.
		let root = workspace_root();
		ensure_workspace_read_allowed(&root).map_err(|_| {
			ToolExecutionError::permission_denied(
				"workspace-wide symbol search is denied by the task read scope; pass explicit \
in-scope `paths` instead",
			)
		})?;
		if let Ok(canon) = root.canonicalize_plain() {
			visited.insert(canon);
		}
		walk_rs_files(
			&root,
			&mut visited,
			&mut candidates,
			MAX_WALK_FILES,
			&mut scanned,
			&mut walk_truncated,
		);
	} else {
		for raw in &q.paths {
			let resolved = resolve_workspace_path(raw)?;
			if resolved.is_file() {
				if is_rust_file(&resolved) {
					candidates.push(resolved);
				}
			} else if resolved.is_dir() {
				if let Ok(canon) = resolved.canonicalize_plain()
					&& !visited.insert(canon)
				{
					continue;
				}
				walk_rs_files(
					&resolved,
					&mut visited,
					&mut candidates,
					MAX_WALK_FILES,
					&mut scanned,
					&mut walk_truncated,
				);
			} else {
				return Err(ToolExecutionError::other(format!(
					"path '{}' does not exist (pass an existing file or directory)",
					display_relative(&resolved)
				)));
			}
		}
	}

	// Deterministic order + rel-based dedupe (explicit files may overlap walked directories).
	let mut pairs: Vec<(String, PathBuf)> = candidates
		.into_iter()
		.map(|p| (display_relative(&p), p))
		.collect();
	pairs.sort_by(|a, b| a.0.cmp(&b.0));
	pairs.dedup_by(|a, b| a.0 == b.0);

	let mut loaded: Vec<LoadedFile> = Vec::new();
	let mut scope_truncated = false;
	for (rel, path) in pairs {
		if loaded.len() >= MAX_SCOPE_FILES {
			scope_truncated = true;
			break;
		}
		if is_secret_path(&path) {
			continue;
		}
		let Ok(content) = read_bounded_utf8(&path, MAX_TOOL_FILE_BYTES) else {
			continue;
		};
		// Symbol-driven sweeps pre-filter to files mentioning any needle before outline parsing.
		if q.paths.is_empty()
			&& !q.symbols.is_empty()
			&& !mentions_any_symbol(&content, &q.symbols)
		{
			continue;
		}
		loaded.push(LoadedFile { rel, content });
	}

	if walk_truncated {
		notes.push(format!(
			"scope: walk truncated at {MAX_WALK_FILES} candidate file(s)"
		));
	}
	if scope_truncated {
		notes.push(format!(
			"scope: file set truncated at {MAX_SCOPE_FILES} file(s)"
		));
	}
	Ok(Scope { loaded, notes })
}

fn is_rust_file(path: &Path) -> bool {
	path.extension()
		.and_then(|e| e.to_str())
		.is_some_and(|e| e.eq_ignore_ascii_case("rs"))
}

fn mentions_any_symbol(content: &str, symbols: &[String]) -> bool {
	symbols.iter().any(|s| {
		let leaf = s.rsplit("::").next().unwrap_or(s);
		content.contains(s.as_str()) || content.contains(leaf)
	})
}

/// Deterministic (name-sorted) recursive `.rs` collector skipping ignored dirs, symlinks, and
/// secret paths. `truncated` is set when the walk hit the candidate cap.
fn walk_rs_files(
	dir: &Path,
	visited: &mut HashSet<PathBuf>,
	out: &mut Vec<PathBuf>,
	cap: usize,
	scanned: &mut usize,
	truncated: &mut bool,
) {
	if out.len() >= cap || *scanned >= MAX_WALK_SCAN {
		if out.len() >= cap {
			*truncated = true;
		}
		return;
	}
	let Ok(entries) = fs::read_dir(dir) else {
		return;
	};
	let mut entries: Vec<_> = entries.filter_map(|e| e.ok()).collect();
	entries.sort_by_key(|e| e.file_name());

	for entry in entries {
		if out.len() >= cap {
			*truncated = true;
			return;
		}
		let Ok(ft) = entry.file_type() else {
			continue;
		};
		if ft.is_symlink() {
			continue;
		}
		let path = entry.path();
		if ft.is_dir() {
			let name = entry.file_name();
			if IGNORED_DIRS.contains(&name.to_string_lossy().as_ref()) {
				continue;
			}
			let Ok(canon) = path.canonicalize_plain() else {
				continue;
			};
			if !visited.insert(canon) {
				continue;
			}
			walk_rs_files(&path, visited, out, cap, scanned, truncated);
		} else if ft.is_file() && is_rust_file(&path) && !is_secret_path(&path) {
			*scanned += 1;
			out.push(path);
		}
	}
}
