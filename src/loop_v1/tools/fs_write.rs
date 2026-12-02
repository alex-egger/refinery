//! Workspace mutation tools (`patch_lines`, `append_file`, `write_file`, `create_directory`, `move_file`, `delete_file`).
//!
//! Submodules:
//! - [`patch`]: Strongly-typed `PatchLines` (`EditOp`, `LineEdit`), atomic multi-hunk patching, and preview windows.

mod patch;

pub use patch::PatchLines;

use patch::{PatchOutcome, build_post_edit_preview};

use core::result::Result;
use std::{fs, path::Path};

use rig::tool::ToolExecutionError;

use super::workspace::{
	MAX_TOOL_FILE_BYTES, active_verify_tracker, atomic_write_file, content_revision,
	count_file_lines, display_relative, ensure_not_workspace_root, read_bounded_utf8,
	resolve_workspace_write_path, split_file_lines,
};

fn with_verify_hint(mut msg: String, rel_paths: &[&str]) -> String {
	let mut latest_hint = None;
	for &p in rel_paths {
		if let Some(hint) = active_verify_tracker().record_mutation(p) {
			latest_hint = Some(hint);
		}
	}
	if let Some(hint) = latest_hint {
		msg.push('\n');
		msg.push_str(&hint);
	}
	msg
}

/// Create a directory (and any missing parent directories) inside the workspace.
#[rig::rig_tool(
	description = "Create a directory and all missing parent directories.",
	params(dir = "Directory path to create")
)]
pub fn create_directory(dir: String) -> Result<String, ToolExecutionError> {
	let resolved = resolve_workspace_write_path(&dir)?;
	if resolved.exists() && !resolved.is_dir() {
		return Err(ToolExecutionError::other(format!(
			"'{}' already exists and is not a directory",
			display_relative(&resolved)
		)));
	}

	fs::create_dir_all(&resolved).map_err(|e| ToolExecutionError::other(e.to_string()))?;
	Ok(format!(
		"created directory: {}",
		display_relative(&resolved)
	))
}

/// Create or overwrite a full file inside the workspace, creating parent directories if needed.
#[rig::rig_tool(
	description = "Create or overwrite a file inside the workspace (prefer patch_lines for edits).",
	params(
		file = "Workspace file path to write",
		content = "Full UTF-8 content to write"
	)
)]
pub fn write_file(file: String, content: String) -> Result<String, ToolExecutionError> {
	let resolved = resolve_workspace_write_path(&file)?;
	if resolved.is_dir() {
		return Err(ToolExecutionError::other(format!(
			"'{}' is a directory, cannot overwrite with a file",
			display_relative(&resolved)
		)));
	}

	atomic_write_file(&resolved, content.as_bytes())?;
	let total_lines = count_file_lines(&content);
	let new_rev = content_revision(&content);
	let rel = display_relative(&resolved);

	Ok(with_verify_hint(
		format!(
			"wrote: {rel} ({} bytes, {total_lines} lines, rev={new_rev})",
			content.len()
		),
		&[&rel],
	))
}

/// Append text to the end of a workspace file (creating it if missing) and return fresh tail `LINE#HASH` anchors.
#[rig::rig_tool(
	description = "Append UTF-8 text to EOF without reading first. Returns updated line count.",
	params(
		file = "Workspace file path to append to",
		content = "UTF-8 text to append",
		ensure_newline = "Insert newline before content if missing (default: true)",
		compact = "Skip post-edit preview in confirmation (default: false)"
	)
)]
pub fn append_file(
	file: String,
	content: String,
	ensure_newline: Option<bool>,
	compact: Option<bool>,
) -> Result<String, ToolExecutionError> {
	if content.is_empty() {
		return Err(ToolExecutionError::other("`content` must not be empty"));
	}

	let resolved = resolve_workspace_write_path(&file)?;
	if resolved.is_dir() {
		return Err(ToolExecutionError::other(format!(
			"'{}' is a directory, cannot append to a directory",
			display_relative(&resolved)
		)));
	}

	let existing = if resolved.exists() {
		read_bounded_utf8(&resolved, MAX_TOOL_FILE_BYTES)?
	} else {
		String::new()
	};

	let rel_name = display_relative(&resolved);
	let outcome = append_to_text(&existing, &content, ensure_newline.unwrap_or(true));
	let old_rev = content_revision(&existing);
	let new_rev = content_revision(&outcome.new_content);

	atomic_write_file(&resolved, outcome.new_content.as_bytes())?;
	let preview_block = if compact.unwrap_or(false) {
		String::new()
	} else {
		format!("\n{}", outcome.preview)
	};

	Ok(with_verify_hint(
		format!(
			"appended: {rel_name} (total_lines: {}, rev={old_rev}->{new_rev}){preview_block}",
			outcome.total_lines
		),
		&[&rel_name],
	))
}

fn append_to_text(existing: &str, addition: &str, ensure_newline: bool) -> PatchOutcome {
	let newline =
		if existing.contains("\r\n") || (existing.is_empty() && addition.contains("\r\n")) {
			"\r\n"
		} else {
			"\n"
		};

	let prev_lines = count_file_lines(existing);
	let mut combined = String::with_capacity(existing.len() + addition.len() + 4);
	combined.push_str(existing);
	if ensure_newline && !existing.is_empty() && !existing.ends_with('\n') {
		combined.push_str(newline);
	}
	combined.push_str(addition);
	if !combined.ends_with('\n') {
		combined.push_str(newline);
	}

	let split = split_file_lines(&combined);
	let owned_lines: Vec<String> = split.lines.into_iter().map(str::to_owned).collect();
	let new_lo = if ensure_newline || existing.is_empty() || existing.ends_with('\n') {
		prev_lines
	} else {
		prev_lines.saturating_sub(1)
	};
	let new_hi = owned_lines.len();
	let preview = build_post_edit_preview(&owned_lines, &[(new_lo, new_hi)]);

	PatchOutcome {
		new_content: combined,
		applied: 1,
		total_lines: owned_lines.len(),
		preview,
	}
}

/// Cheap destination identity: only regular files are read; directories are never traversed.
fn destination_revision_note(path: &Path) -> String {
	if !fs::metadata(path).is_ok_and(|m| m.is_file()) {
		return String::new();
	}
	match read_bounded_utf8(path, MAX_TOOL_FILE_BYTES) {
		Ok(content) => format!(" (rev={})", content_revision(&content)),
		Err(_) => String::new(),
	}
}

/// Move or rename a file or directory within the workspace.
#[rig::rig_tool(
	description = "Move or rename a file or directory inside the workspace. Regular-file destinations report their full-content `rev=<id>`.",
	params(
		from = "Source path",
		to = "Destination path",
		overwrite = "Allow overwriting existing destination file (default: false)"
	)
)]
pub fn move_file(
	from: String,
	to: String,
	overwrite: Option<bool>,
) -> Result<String, ToolExecutionError> {
	let src = resolve_workspace_write_path(&from)?;
	let dst = resolve_workspace_write_path(&to)?;

	ensure_not_workspace_root(&src, "move")?;
	ensure_not_workspace_root(&dst, "overwrite")?;

	if !src.exists() && src.symlink_metadata().is_err() {
		return Err(ToolExecutionError::other(format!(
			"source '{}' does not exist",
			display_relative(&src)
		)));
	}

	let rel_src = display_relative(&src);
	let rel_dst = display_relative(&dst);

	if src == dst {
		return Ok(format!(
			"moved: {rel_src} -> {rel_dst} (unchanged){}",
			destination_revision_note(&dst)
		));
	}

	if src.is_dir() && dst.starts_with(&src) {
		return Err(ToolExecutionError::other(format!(
			"cannot move directory '{rel_src}' inside itself ('{rel_dst}')"
		)));
	}

	if dst.exists() || dst.symlink_metadata().is_ok() {
		if !overwrite.unwrap_or(false) {
			return Err(ToolExecutionError::other(format!(
				"destination '{rel_dst}' already exists (pass `overwrite: true` to replace an existing file)"
			)));
		}
		if src.is_dir() || dst.is_dir() {
			return Err(ToolExecutionError::other(format!(
				"refusing to overwrite directory target '{rel_dst}'; delete or move it explicitly first"
			)));
		}
	}

	if let Some(parent) = dst.parent() {
		fs::create_dir_all(parent).map_err(|e| ToolExecutionError::other(e.to_string()))?;
	}

	fs::rename(&src, &dst).map_err(|e| ToolExecutionError::other(e.to_string()))?;
	Ok(with_verify_hint(
		format!(
			"moved: {rel_src} -> {rel_dst}{}",
			destination_revision_note(&dst)
		),
		&[&rel_src, &rel_dst],
	))
}

/// Delete a file or directory inside the workspace.
#[rig::rig_tool(
	description = "Delete a file or directory inside the workspace.",
	params(
		path = "Path to delete",
		recursive = "Recursively remove non-empty directory (default: false)"
	)
)]
pub fn delete_file(
	path: String,
	recursive: Option<bool>,
) -> Result<String, ToolExecutionError> {
	let resolved = resolve_workspace_write_path(&path)?;
	ensure_not_workspace_root(&resolved, "delete")?;

	let rel = display_relative(&resolved);
	let meta = resolved
		.symlink_metadata()
		.map_err(|_| ToolExecutionError::other(format!("'{rel}' does not exist")))?;

	let kind = if meta.file_type().is_symlink() || meta.is_file() {
		fs::remove_file(&resolved).map_err(|e| ToolExecutionError::other(e.to_string()))?;
		"file"
	} else if meta.is_dir() {
		if recursive.unwrap_or(false) {
			fs::remove_dir_all(&resolved)
				.map_err(|e| ToolExecutionError::other(e.to_string()))?;
		} else {
			fs::remove_dir(&resolved).map_err(|e| {
				ToolExecutionError::other(format!(
					"failed to remove directory '{rel}' ({e}) — pass `recursive: true` for non-empty directories"
				))
			})?;
		}
		"directory"
	} else {
		return Err(ToolExecutionError::other(format!(
			"unsupported file type at '{rel}'"
		)));
	};

	Ok(with_verify_hint(format!("deleted {kind}: {rel}"), &[&rel]))
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn test_append_to_text_outcomes() {
		let res = append_to_text("line 1\n", "line 2", true);
		assert_eq!(res.total_lines, 2);
		assert_eq!(res.new_content, "line 1\nline 2\n");
	}

	#[test]
	fn write_append_and_move_report_content_revisions() {
		use crate::loop_v1::tools::workspace::WORKSPACE_ROOT;
		use std::sync::atomic::{AtomicUsize, Ordering};

		static NEXT_SANDBOX: AtomicUsize = AtomicUsize::new(1);
		let id = NEXT_SANDBOX.fetch_add(1, Ordering::Relaxed);
		let rel_dir = format!("target/tool_test_rev_write_{}_{}", std::process::id(), id);
		let abs_dir = WORKSPACE_ROOT.join(&rel_dir);
		fs::create_dir_all(&abs_dir).unwrap();

		let src = format!("{rel_dir}/src.txt");
		let initial = "one\ntwo\n";
		let wrote = write_file(src.clone(), initial.to_string()).unwrap();
		assert!(
			wrote.contains(&format!("rev={}", content_revision(initial))),
			"{wrote}"
		);

		let appended_content = "one\ntwo\nthree\n";
		let appended =
			append_file(src.clone(), "three".into(), Some(true), Some(true)).unwrap();
		assert!(
			appended.contains(&format!(
				"rev={}->{}",
				content_revision(initial),
				content_revision(appended_content)
			)),
			"{appended}"
		);
		assert!(!appended.contains("2#"), "compact must suppress previews");

		let dst = format!("{rel_dir}/dst.txt");
		let moved = move_file(src, dst, Some(false)).unwrap();
		assert!(
			moved.contains(&format!("rev={}", content_revision(appended_content))),
			"{moved}"
		);

		let nested = format!("{rel_dir}/nested");
		fs::create_dir_all(WORKSPACE_ROOT.join(&nested)).unwrap();
		let moved_dir = move_file(nested, format!("{rel_dir}/nested2"), Some(false)).unwrap();
		assert!(!moved_dir.contains("rev="), "{moved_dir}");

		fs::remove_dir_all(&abs_dir).unwrap();
	}
}
