//! What each file would become, the report line for the whole rename, and writing it out.

use std::path::PathBuf;

use rig::tool::ToolExecutionError;

use super::options::Options;
use super::{RefactorRenameArgs, replace_in_source};
use crate::workspace::{
	MAX_TOOL_FILE_BYTES, active_verify_tracker, atomic_write_file, display_relative,
	ensure_workspace_read_allowed, has_nul_byte, is_secret_path, read_bounded_bytes,
};

/// One file the rename would change, with the content it would have afterwards.
pub(super) struct PendingRewrite {
	pub(super) abs_path: PathBuf,
	pub(super) rel_path: String,
	pub(super) new_content: String,
	pub(super) count: usize,
}

/// Read every candidate file and work out what would change in it. A file that is secret, may
/// not be read, is binary, or holds no occurrence of `find` is left out.
pub(super) fn rewrites(
	files: &[PathBuf],
	args: &RefactorRenameArgs,
	opts: &Options,
) -> Vec<PendingRewrite> {
	let mut rewrites = Vec::new();
	for path in files {
		if is_secret_path(path) || ensure_workspace_read_allowed(path).is_err() {
			continue;
		}
		let Ok(bytes) = read_bounded_bytes(path, MAX_TOOL_FILE_BYTES) else {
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
			opts.word_boundary,
			opts.code_only && is_rs,
		);
		if count > 0 {
			rewrites.push(PendingRewrite {
				rel_path: display_relative(path),
				abs_path: path.clone(),
				new_content: updated,
				count,
			});
		}
	}
	rewrites
}

/// What the rename did, or would do: the rename itself, how many occurrences across how many
/// files, and one line per file.
pub(super) fn headline(args: &RefactorRenameArgs, rewrites: &[PendingRewrite]) -> String {
	let total: usize = rewrites.iter().map(|rw| rw.count).sum();
	let summary: Vec<String> = rewrites
		.iter()
		.map(|rw| format!("  {} ({}x)", rw.rel_path, rw.count))
		.collect();
	format!(
		"renamed '{}' -> '{}' ({total} occurrences across {} file(s)):\n{}",
		args.find,
		args.replace,
		rewrites.len(),
		summary.join("\n")
	)
}

/// Write every rewrite atomically, and keep the last hint the verify tracker gives back.
pub(super) fn write_all(
	rewrites: &[PendingRewrite],
) -> Result<Option<String>, ToolExecutionError> {
	let mut latest_hint = None;
	for rw in rewrites {
		atomic_write_file(&rw.abs_path, rw.new_content.as_bytes())?;
		if let Some(hint) = active_verify_tracker().record_mutation(&rw.rel_path) {
			latest_hint = Some(hint);
		}
	}
	Ok(latest_hint)
}
