//! The `patch_lines` tool: its arguments, its schema, and what it answers.

use rig::tool::ToolExecutionError;
use serde::Deserialize;
use serde_json::{Value, json};

use super::super::with_verify_hint;
use super::apply::apply_edits_to_text;
use super::edit::LineEdit;
use crate::workspace::{
	MAX_TOOL_FILE_BYTES, active_cargo_lock, atomic_write_file, content_revision,
	display_relative, read_bounded_utf8, resolve_workspace_write_path,
};

#[derive(Debug, Default, Deserialize)]
pub struct PatchLinesArgs {
	pub file: String,
	pub edits: Vec<LineEdit>,
	/// Optional full-content revision from the read that produced the anchors (empty = omitted).
	#[serde(default)]
	pub expected_rev: Option<String>,
	#[serde(default)]
	pub verify: Option<bool>,
	#[serde(default)]
	pub rollback_on_failure: Option<bool>,
	#[serde(default)]
	pub compact: Option<bool>,
	#[serde(default)]
	pub dry_run: Option<bool>,
}

/// Surgically edit a workspace file using `LINE#HASH` anchors from `read_file`, `file_outline`, `grep`, or `cargo_check`.
pub struct PatchLines;

impl rig::tool::Tool for PatchLines {
	const NAME: &'static str = "patch_lines";
	type Error = ToolExecutionError;
	type Args = PatchLinesArgs;
	type Output = String;

	fn description(&self) -> String {
		"Surgically edit, micro-substitute (`op: 'sub'`), insert into, append to (`op: 'append'`), or delete line ranges in a workspace file using `LINE#HASH` anchors. Multiple non-overlapping edits can be batched atomically, returning compact post-edit `LINE#HASH` anchors so follow-up edits do not need `read_file`. Optional `expected_rev` guards against stale reads; every result reports old->new revisions.".to_string()
	}

	fn parameters(&self) -> Value {
		json!({
			"type": "object",
			"properties": {
				"file": {
					"type": "string",
					"description": "Workspace-relative path to the file to edit"
				},
				"expected_rev": {
					"type": "string",
					"description": "Optional full-content rev from the read that produced the anchors; on mismatch the edit is rejected with a narrow-reread hint (empty = omitted)"
				},
				"verify": {
					"type": "boolean",
					"description": "Optional flag to run an inline pre-flight `cargo check` on Rust edits before concluding (default: false). Rolls back on compiler error."
				},
				"rollback_on_failure": {
					"type": "boolean",
					"description": "When `verify: true`, automatically revert the edit if `cargo check` fails (default: true)."
				},
				"compact": {
					"type": "boolean",
					"description": "Optional flag to return a minimal 1-line confirmation with no preview (default: false). The normal preview already shows only changed lines with fresh anchors"
				},
				"dry_run": {
					"type": "boolean",
					"description": "Preview affected line changes and diff without modifying the file on disk (default: false)"
				},
				"edits": {
					"type": "array",
					"description": "Non-overlapping line edits to apply atomically",
					"items": {
						"type": "object",
						"properties": {
							"op": {
								"type": "string",
								"enum": ["replace", "sub", "insert_after", "insert_before", "append", "delete"],
								"description": "Edit mode (defaults to 'replace'). Use 'sub' with `find` + `replace` for inline/substring micro-edits without re-emitting full lines; 'insert_after'/'insert_before' to insert relative to `start`; 'append' to append `replacement` at EOF without needing `start`; 'delete' to remove `start..=end`."
							},
							"start": {
								"type": "string",
								"description": "Anchor `LINE#HASH` (e.g. `42#a7`), `BOF`, or `EOF` (optional when `op` is 'append')"
							},
							"end": {
								"type": "string",
								"description": "Optional inclusive end anchor `LINE#HASH` for 'replace', 'sub', or 'delete' (defaults to `start`)"
							},
							"replacement": {
								"type": "string",
								"description": "Full replacement or inserted line(s) separated by `\\n` for 'replace', 'insert_after', 'insert_before', or 'append'"
							},
							"find": {
								"type": "string",
								"description": "Exact substring (or multi-line snippet) to match inside `start..=end` when `op` is 'sub'"
							},
							"replace": {
								"type": "string",
								"description": "Replacement substring when `op` is 'sub' (pass \"\" to delete `find`)"
							},
							"all": {
								"type": "boolean",
								"description": "When `op` is 'sub', replace every occurrence of `find` in `start..=end` (defaults to false, which requires a single unambiguous match)"
							}
						}
					}
				}
			},
			"required": ["file", "edits"]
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

refinery_base::tool_chain!(PatchLines, |self, args| patch_lines_exec(args).await);

/// Identity wording for a rolled-back pre-flight edit: only the restored rev is live.
pub(super) fn preflight_rollback_identity(old_rev: &str, new_rev: &str) -> String {
	format!("restored rev={old_rev}, prospective rev={new_rev} discarded")
}

/// Identity wording for a retained failed pre-flight edit (new content stays live, verify pending).
pub(super) fn preflight_retained_identity(new_rev: &str) -> String {
	format!("edit retained at rev={new_rev}; verification pending")
}

pub(super) async fn patch_lines_exec(
	args: PatchLinesArgs,
) -> Result<String, ToolExecutionError> {
	let resolved = resolve_workspace_write_path(&args.file)?;
	if resolved.is_dir() {
		return Err(ToolExecutionError::other(format!(
			"'{}' is a directory, not a file",
			display_relative(&resolved)
		)));
	}

	let rel_name = display_relative(&resolved);
	let should_verify = args.verify.unwrap_or(false);
	let rollback = args.rollback_on_failure.unwrap_or(true);
	let is_rust_file = rel_name.ends_with(".rs") || rel_name.ends_with("Cargo.toml");
	let is_dry_run = args.dry_run.unwrap_or(false);

	// Hold the per-target Cargo lock across read -> write -> preflight check -> rollback when
	// `verify: true` so concurrent subagents sharing a target dir cannot interleave preflight builds.
	let _cargo_guard = if !is_dry_run && should_verify && is_rust_file {
		Some(active_cargo_lock().lock_owned().await)
	} else {
		None
	};

	let raw = read_bounded_utf8(&resolved, MAX_TOOL_FILE_BYTES)?;
	let old_rev = content_revision(&raw);
	if let Some(expected) = args
		.expected_rev
		.as_deref()
		.map(str::trim)
		.filter(|s| !s.is_empty())
		&& expected != old_rev
	{
		return Err(ToolExecutionError::other(format!(
			"revision mismatch in '{rel_name}': expected_rev={expected}, current rev={old_rev}; re-read the file narrowly (e.g. `read_file` with `ranges` around the intended lines) and retry with the fresh rev"
		)));
	}

	let outcome = apply_edits_to_text(&raw, &args.edits, &rel_name)?;
	let new_rev = content_revision(&outcome.new_content);
	let rev_chain = format!("{old_rev}->{new_rev}");

	let noun = if outcome.applied == 1 {
		"edit"
	} else {
		"edits"
	};

	if is_dry_run {
		let is_compact = args.compact.unwrap_or(false);
		let preview_block = if is_compact {
			String::new()
		} else {
			format!("{}\n", outcome.preview)
		};
		return Ok(format!(
			"patch_lines (dry run): would apply {} {noun} to {rel_name} (total_lines: {}, rev={rev_chain}; prospective only)\n{preview_block}(dry run: file was not modified on disk)",
			outcome.applied, outcome.total_lines
		));
	}

	atomic_write_file(&resolved, outcome.new_content.as_bytes())?;

	if should_verify && is_rust_file {
		let (ok, check_report) = crate::cargo::run_preflight_check_locked().await?;
		if !ok {
			if rollback {
				let _ = atomic_write_file(&resolved, raw.as_bytes());
				let identity = preflight_rollback_identity(&old_rev, &new_rev);
				return Ok(format!(
					"patch_lines: pre-flight check failed (edit rolled back to prevent broken state; {identity}):\n{check_report}\nFix the compiler errors above and re-apply."
				));
			}
			let identity = preflight_retained_identity(&new_rev);
			return Ok(with_verify_hint(
				format!("patch_lines: pre-flight check failed ({identity}):\n{check_report}"),
				&[&rel_name],
			));
		}
		let is_compact = args.compact.unwrap_or(false);
		let preview_block = if is_compact {
			String::new()
		} else {
			format!("{}\n", outcome.preview)
		};
		return Ok(with_verify_hint(
			format!(
				"patched: {rel_name} (applied {} {noun}, total_lines: {}, rev={rev_chain})\n{preview_block}[pre-flight: cargo check passed ✓]",
				outcome.applied, outcome.total_lines
			),
			&[&rel_name],
		));
	}
	let verify_suffix = if should_verify {
		"\n[pre-flight: skipped (non-Rust file)]"
	} else {
		""
	};

	let is_compact = args.compact.unwrap_or(false);
	let preview_block = if is_compact {
		String::new()
	} else {
		format!("\n{}", outcome.preview)
	};

	Ok(with_verify_hint(
		format!(
			"patched: {rel_name} (applied {} {noun}, total_lines: {}, rev={rev_chain}){preview_block}{verify_suffix}",
			outcome.applied, outcome.total_lines
		),
		&[&rel_name],
	))
}
