//! Workspace file crawling and bounded added-file collection for checkpoint diffs.

use std::{
	fs,
	path::{Path, PathBuf},
};

use rig::tool::ToolExecutionError;

use crate::loop_v1::tools::workspace::{
	IGNORED_DIRS, active_task_scope, has_nul_byte, is_secret_path,
};

use super::{
	AddedFilesSince, MAX_CHECKPOINT_ADDED_FILES, MAX_CHECKPOINT_FILE_BYTES,
	MAX_CHECKPOINT_FILES, WorkspaceCheckpoint,
};

/// Collect eligible workspace files created after a full checkpoint, sorted for
/// deterministic output and capped so a busy workspace cannot flood the diff.
/// Scoped checkpoints only track their explicitly requested files, so there is
/// nothing to add for them.
pub(super) fn collect_added_files_since(cp: &WorkspaceCheckpoint) -> AddedFilesSince {
	let mut out = AddedFilesSince::default();
	if !cp.is_full {
		return out;
	}

	let root = cp.root.as_path();
	let mut candidates = Vec::new();
	let mut skipped = 0usize;
	let mut crawl_capped = false;
	let mut build_inputs_complete = true;
	if collect_workspace_files(
		root,
		root,
		&mut candidates,
		&mut skipped,
		&mut crawl_capped,
		&mut build_inputs_complete,
	)
	.is_err()
	{
		return out;
	}
	out.scan_capped = crawl_capped;

	let scoped = active_task_scope().filter(|s| !s.is_unrestricted());
	for (rel_path, abs_path, _meta) in candidates {
		if cp.files.contains_key(&rel_path) || is_secret_path(&abs_path) {
			continue;
		}
		if let Some(scope) = &scoped
			&& !scope.allows_write_rel(&rel_path)
		{
			continue;
		}
		// Match restore/save eligibility: binary assets are not diffable text.
		if fs::read(&abs_path)
			.map(|bytes| has_nul_byte(&bytes))
			.unwrap_or(false)
		{
			continue;
		}
		if out.paths.len() < MAX_CHECKPOINT_ADDED_FILES {
			out.paths.push(rel_path);
		} else {
			out.omitted += 1;
		}
	}
	out.paths.sort();
	out
}

/// Walk `current` without following symlinks, skipping `IGNORED_DIRS`, secret files, and
/// files larger than `MAX_CHECKPOINT_FILE_BYTES`.
pub(super) fn collect_workspace_files(
	current: &Path,
	root: &Path,
	out: &mut Vec<(String, PathBuf, fs::Metadata)>,
	skipped: &mut usize,
	crawl_capped: &mut bool,
	build_inputs_complete: &mut bool,
) -> Result<(), ToolExecutionError> {
	if *crawl_capped {
		*build_inputs_complete = false;
		return Ok(());
	}
	let rd = match fs::read_dir(current) {
		Ok(rd) => rd,
		Err(_) => {
			if path_is_under_package_source(root, current) {
				*build_inputs_complete = false;
			}
			return Ok(());
		}
	};

	for entry in rd.flatten() {
		if out.len() >= MAX_CHECKPOINT_FILES {
			*crawl_capped = true;
			*build_inputs_complete = false;
			return Ok(());
		}

		// `entry.file_type()` inspects `lstat` directly without following symlinks!
		let Ok(ft) = entry.file_type() else {
			if path_is_under_package_source(root, &entry.path()) {
				*build_inputs_complete = false;
			}
			continue;
		};
		if ft.is_symlink() {
			if path_is_under_package_source(root, &entry.path()) {
				*build_inputs_complete = false;
			}
			continue;
		}

		let path = entry.path();
		let fname = entry.file_name();
		let fname_str = fname.to_string_lossy();

		if ft.is_dir() {
			if IGNORED_DIRS.contains(&fname_str.as_ref()) {
				if path_is_under_package_source(root, &path) {
					*build_inputs_complete = false;
				}
				continue;
			}
			collect_workspace_files(
				&path,
				root,
				out,
				skipped,
				crawl_capped,
				build_inputs_complete,
			)?;
		} else if ft.is_file() {
			if is_secret_path(&path) {
				if path_is_under_package_source(root, &path) {
					*build_inputs_complete = false;
				}
				continue;
			}
			let Ok(meta) = entry.metadata() else {
				if path_is_under_package_source(root, &path) {
					*build_inputs_complete = false;
				}
				continue;
			};
			if meta.len() > MAX_CHECKPOINT_FILE_BYTES {
				*skipped += 1;
				continue;
			}
			let rel = match path.strip_prefix(root) {
				Ok(r) => r.to_string_lossy().replace('\\', "/"),
				Err(_) => continue,
			};
			out.push((rel, path, meta));
		}
	}
	Ok(())
}

fn path_is_under_package_source(root: &Path, path: &Path) -> bool {
	path.strip_prefix(root).is_ok_and(|relative| {
		relative
			.components()
			.next()
			.is_some_and(|component| component.as_os_str() == "src")
	})
}
