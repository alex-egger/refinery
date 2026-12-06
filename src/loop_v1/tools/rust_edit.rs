//! Semantic, source-preserving Rust editing tool (`rust_edit`).
//!
//! A single-argument-schema native Rig tool that edits Rust source files by name-driven
//! AST selection (`syn`) plus exact source-span splicing. The file is never
//! pretty-printed or reformatted: every operation replaces, inserts, or removes a
//! byte range, so untouched lines — including comments, doc-comments, string literals,
//! and formatting quirks — remain byte-identical.
//!
//! Operations (`operation` field):
//! - `replace_item`: uniquely locate a top-level item (`Type`, `fn name`, `mod m`, …) or
//!   an inherent-impl method (`Type::method`) and replace exactly its source span.
//! - `insert_impl_method`: locate the unique inherent `impl Target` block and append a
//!   validated replacement method (duplicate names rejected) at the body's indentation.
//! - `update_visibility`: rewrite only the visibility token span of the selected item
//!   (`private`, `pub`, `pub(crate)`, `pub(super)`, or a validated `pub(in <path>)`).
//! - `change_signature`: splice only the function/method header (attrs → body brace),
//!   preserving the original body, attributes, and surrounding comments.
//! - `create_facade`: add `pub use <module>::<item>;` re-exports to a facade file,
//!   skipping exports that already exist and deduplicating within the request.
//!
//! Guarantees:
//! - **Validated before and after**: the file must parse with `syn` before planning an
//!   edit and the edited content must parse again before any write; malformed
//!   replacements and ambiguous or missing selections fail without touching disk.
//! - **Sandboxed**: reads resolve through `super::workspace::resolve_workspace_path`
//!   and writes through `resolve_workspace_write_path` (root containment, task
//!   read/write scopes, credential blocking), with `atomic_write_file` (tmp + rename)
//!   for the actual mutation. Only `.rs` files are accepted.
//! - **Revision-gated**: `expected_revision` (the revision id reported by `code_context`,
//!   read tools, or a previous `rust_edit` result) must match the on-disk content or the
//!   call fails before any mutation; every result reports the new revision.
//! - **No side effects**: never runs Cargo or formatters, never calls an LLM or network;
//!   real writes only mark the workspace build-verification tracker dirty
//!   (`record_mutation`) so the existing `cargo_verify` flow stays authoritative.
//!
//! Registration (host `src/loop_v1/tools.rs`, handled by the orchestrator):
//!
//! ```text
//! mod rust_edit;
//! // …in ToolRegistry::new_with_tools:
//! .tool(rust_edit::RustEdit)
//! // and add 1 to NATIVE_TOOL_COUNT.
//! ```
//!
//! Submodules:
//! - [`operations`]: the five edit operations, each planning one `AppliedEdit` splice.
//! - [`locate`]: `item` selector parsing and exact item/method span location.
//! - [`lex`]: comment- and string-aware lexical scanning of top-level items.
//! - [`validate`]: argument validation and signature/visibility/re-export spec parsing.
//! - [`text`]: indentation, line math, revisions, anchors, diff clipping, report rendering.

use rig::tool::ToolExecutionError;
use serde::Deserialize;
use serde_json::{Value, json};

use super::{
	diff::generate_file_diff,
	workspace::{
		MAX_TOOL_FILE_BYTES, active_verify_tracker, atomic_write_file, display_relative,
		read_bounded_utf8, resolve_workspace_path, resolve_workspace_write_path,
	},
};

mod lex;
mod locate;
mod operations;
mod text;
mod validate;

use operations::{
	op_change_signature, op_create_facade, op_insert_impl_method, op_replace_item,
	op_update_visibility,
};
use text::{anchor_of, content_revision, render_outcome};

/// Maximum characters of unified diff rendered by a `dry_run` preview.
const MAX_DIFF_CHARS: usize = 24_000;

// ── arguments ────────────────────────────────────────────────────────────────

/// Arguments for [`RustEdit`]. One schema; per-operation requirements are validated
/// explicitly in [`rust_edit_exec`] so misuse fails with actionable messages.
#[derive(Debug, Clone, Deserialize)]
pub struct RustEditArgs {
	/// Edit to apply: `replace_item`, `insert_impl_method`, `update_visibility`,
	/// `change_signature`, or `create_facade`.
	pub operation: String,
	/// Workspace-relative Rust source file (`.rs`) to edit.
	pub file: String,
	/// Item selector: top-level `Type`/`fn name` or inherent-impl method `Type::method`
	/// (required for `replace_item`, `update_visibility`, `change_signature`).
	#[serde(default)]
	pub item: Option<String>,
	/// Full replacement Rust item text (required for `replace_item`,
	/// `insert_impl_method`).
	#[serde(default)]
	pub replacement: Option<String>,
	/// Type name of the unique inherent `impl` block (required for `insert_impl_method`).
	#[serde(default)]
	pub impl_target: Option<String>,
	/// New visibility for `update_visibility`.
	#[serde(default)]
	pub visibility: Option<String>,
	/// New function signature or complete function item for `change_signature`.
	#[serde(default)]
	pub signature: Option<String>,
	/// Simple re-export specs (`mod::Item`, `mod::item as alias`) for `create_facade`.
	#[serde(default)]
	pub exports: Option<Vec<String>>,
	/// Preview the unified diff and new revision without writing (default false).
	#[serde(default)]
	pub dry_run: Option<bool>,
	/// Optional expected content revision of `file`; stale revisions abort before writing.
	#[serde(default)]
	pub expected_revision: Option<String>,
	/// Return a minimal one-line confirmation instead of the full report (default false).
	#[serde(default)]
	pub compact: Option<bool>,
}

/// Semantic, source-preserving Rust source editor.
pub struct RustEdit;

impl rig::tool::Tool for RustEdit {
	const NAME: &'static str = "rust_edit";
	type Error = ToolExecutionError;
	type Args = RustEditArgs;
	type Output = String;

	fn description(&self) -> String {
		"Semantic Rust source editor: replace exact item spans, insert inherent-impl \
		methods, rewrite visibility tokens or function signatures, and add facade \
		re-exports — selected and validated with syn, byte-range spliced (never \
		reformats), revision-gated, and dry-run capable."
			.to_string()
	}

	fn parameters(&self) -> Value {
		json!({
			"type": "object",
			"required": ["operation", "file"],
			"properties": {
				"operation": {
					"type": "string",
					"enum": [
						"replace_item", "insert_impl_method", "update_visibility",
						"change_signature", "create_facade"
					],
					"description": "Semantic edit to apply"
				},
				"file": {
					"type": "string",
					"description": "Workspace-relative Rust source file (`.rs`) to edit"
				},
				"item": {
					"type": "string",
					"description": "Item selector: top-level `Type`/`fn name` or `Type::method` inherent-impl method (required for replace_item / update_visibility / change_signature)"
				},
				"replacement": {
					"type": "string",
					"description": "Full replacement Rust item text (required for replace_item / insert_impl_method)"
				},
				"impl_target": {
					"type": "string",
					"description": "Type name of the unique inherent `impl` block (required for insert_impl_method)"
				},
				"visibility": {
					"type": "string",
					"description": "New visibility: 'private', 'pub', 'pub(crate)', 'pub(super)', or 'pub(in <path>)' (required for update_visibility)"
				},
				"signature": {
					"type": "string",
					"description": "New function signature (or complete function item); only the header is spliced, the original body is preserved (required for change_signature)"
				},
				"exports": {
					"type": "array",
					"items": { "type": "string" },
					"description": "Simple re-export specs, e.g. 'alpha::Widget' or 'alpha::widget_label as label' (required for create_facade)"
				},
				"dry_run": {
					"type": "boolean",
					"description": "Preview the bounded unified diff and new revision without writing (default false)"
				},
				"expected_revision": {
					"type": "string",
					"description": "Optional content revision of `file` (from code_context/read tools or a previous rust_edit result); a stale revision aborts before any write"
				},
				"compact": {
					"type": "boolean",
					"description": "Return a minimal one-line confirmation instead of the full report (default false)"
				}
			}
		})
	}

	async fn call(
		&self,
		_ctx: &mut rig::tool::ToolContext,
		args: Self::Args,
	) -> Result<Self::Output, Self::Error> {
		rust_edit_exec(args)
	}
}

// ── dispatch ─────────────────────────────────────────────────────────────────

/// Planned edit: fully rendered new content plus reporting metadata.
struct AppliedEdit {
	new_source: String,
	/// Byte range of the edited/inserted region inside `new_source` (for anchors).
	new_region: (usize, usize),
	/// Human-readable outcome line (without the `rust_edit (...)` header).
	summary: String,
}

#[derive(Debug, Clone, Copy)]
enum Operation {
	ReplaceItem,
	InsertImplMethod,
	UpdateVisibility,
	ChangeSignature,
	CreateFacade,
}

impl Operation {
	fn parse(raw: &str) -> Result<Self, ToolExecutionError> {
		Ok(match raw.trim() {
			"replace_item" => Self::ReplaceItem,
			"insert_impl_method" => Self::InsertImplMethod,
			"update_visibility" => Self::UpdateVisibility,
			"change_signature" => Self::ChangeSignature,
			"create_facade" => Self::CreateFacade,
			other => {
				return Err(ToolExecutionError::other(format!(
					"unknown `operation` '{other}': expected one of replace_item, \
					insert_impl_method, update_visibility, change_signature, create_facade"
				)));
			}
		})
	}

	fn label(self) -> &'static str {
		match self {
			Self::ReplaceItem => "replace_item",
			Self::InsertImplMethod => "insert_impl_method",
			Self::UpdateVisibility => "update_visibility",
			Self::ChangeSignature => "change_signature",
			Self::CreateFacade => "create_facade",
		}
	}
}

/// Execute a `rust_edit` call. Pure function of `(args, on-disk content)`: everything is
/// validated and rendered before any write, so failures never leave partial edits.
pub fn rust_edit_exec(args: RustEditArgs) -> Result<String, ToolExecutionError> {
	let op = Operation::parse(&args.operation)?;
	let dry_run = args.dry_run.unwrap_or(false);
	let compact = args.compact.unwrap_or(false);

	let file_arg = args.file.trim();
	if !file_arg.ends_with(".rs") || file_arg.len() < 4 {
		return Err(ToolExecutionError::other(format!(
			"`file` '{file_arg}' must be a workspace-relative Rust source path ending in `.rs`"
		)));
	}

	// Reads stay inside the read scope; real writes additionally enforce the task `owns`
	// scope. Both enforce workspace containment and credential blocking.
	let path = if dry_run {
		resolve_workspace_path(file_arg)?
	} else {
		resolve_workspace_write_path(file_arg)?
	};
	if path.is_dir() {
		return Err(ToolExecutionError::other(format!(
			"`file` '{file_arg}' is a directory, not a Rust source file"
		)));
	}

	let rel = display_relative(&path);
	let source = read_bounded_utf8(&path, MAX_TOOL_FILE_BYTES)?;

	// Pre-parse: refuse to plan edits against a file that is not valid Rust.
	if let Err(e) = syn::parse_file(&source) {
		return Err(ToolExecutionError::other(format!(
			"'{rel}' does not parse as valid Rust (refusing to edit): {e}"
		)));
	}

	// Revision gate: reject stale expectations before planning any mutation.
	let current_rev = content_revision(&source);
	if let Some(expected) = args
		.expected_revision
		.as_deref()
		.map(str::trim)
		.filter(|s| !s.is_empty())
		&& expected != current_rev
	{
		return Err(ToolExecutionError::other(format!(
			"stale `expected_revision` for '{rel}': expected '{expected}' but the file is at \
			revision '{current_rev}' — re-read the file and retry"
		)));
	}

	let applied = match op {
		Operation::ReplaceItem => op_replace_item(&source, &args)?,
		Operation::InsertImplMethod => op_insert_impl_method(&source, &args)?,
		Operation::UpdateVisibility => op_update_visibility(&source, &args)?,
		Operation::ChangeSignature => op_change_signature(&source, &args)?,
		Operation::CreateFacade => op_create_facade(&source, &args)?,
	};

	// Post-validate: the edited content must still parse before any write.
	if applied.new_source != source {
		if let Err(e) = syn::parse_file(&applied.new_source) {
			return Err(ToolExecutionError::other(format!(
				"edited '{rel}' would not parse as valid Rust (no write performed): {e}"
			)));
		}
	}

	let new_rev = content_revision(&applied.new_source);

	if dry_run {
		let diff = generate_file_diff(&rel, Some(&source), Some(&applied.new_source), 3)
			.map(|d| d.render_unified())
			.unwrap_or_default();
		return Ok(render_outcome(
			op,
			&rel,
			&applied.summary,
			None,
			true,
			&new_rev,
			Some(&diff),
			compact,
		));
	}

	// No-op runs (nothing changed) report without writing or dirtying verification.
	if applied.new_source == source {
		return Ok(render_outcome(
			op,
			&rel,
			&applied.summary,
			None,
			false,
			&new_rev,
			None,
			compact,
		));
	}

	atomic_write_file(&path, applied.new_source.as_bytes())?;
	let anchor = anchor_of(&applied.new_source, applied.new_region.0);
	let mut out = render_outcome(
		op,
		&rel,
		&applied.summary,
		anchor.as_deref(),
		false,
		&new_rev,
		None,
		compact,
	);
	// Mark build verification dirty through the existing workspace conventions.
	if let Some(hint) = active_verify_tracker().record_mutation(&rel) {
		out.push('\n');
		out.push_str(&hint);
	}
	Ok(out)
}

#[cfg(test)]
mod tests;
