//! Which roots a rename searches, and the files under them.

use std::{collections::HashSet, path::PathBuf};

use refinery_base::paths::CanonicalizeExt;
use rig::tool::ToolExecutionError;

use super::walk_workspace_files;
use crate::workspace::{
	GlobMatcher, active_task_scope, display_relative, ensure_workspace_write_allowed,
	resolve_workspace_path, workspace_root,
};

/// The roots to search, and the one to name in the report. An explicit `path` is a single root;
/// with none, a task scope that owns specific paths narrows the search to those, and otherwise
/// the whole workspace is the root.
pub(super) fn resolve(
	path: Option<&str>,
) -> Result<(Vec<PathBuf>, PathBuf), ToolExecutionError> {
	let mut search_roots = Vec::new();
	let display_scope_root: PathBuf;
	if let Some(explicit_path) = path {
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
	Ok((search_roots, display_scope_root))
}

/// Every file under `roots`, in order, each once. A root the caller named that does not exist is
/// an error; one a scope contributed and that is gone is skipped.
pub(super) fn collect(
	roots: &[PathBuf],
	glob: Option<&GlobMatcher>,
	explicit: bool,
) -> Result<Vec<PathBuf>, ToolExecutionError> {
	let mut files = Vec::new();
	let mut visited = HashSet::new();
	for root in roots {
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
			walk_workspace_files(root, glob, &mut visited, &mut files)?;
		} else if explicit {
			return Err(ToolExecutionError::other(format!(
				"'{}' does not exist",
				display_relative(root)
			)));
		}
	}
	Ok(files)
}
