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

use crate::loop_v1::paths::CanonicalizeExt;
use rig::tool::ToolExecutionError;
use serde::Deserialize;
use serde_json::{Value, json};
use syn::{Item, Visibility};

use super::{
	diff::generate_file_diff,
	outline::{is_ident_byte, rust_code_byte_ranges},
	workspace::{
		MAX_TOOL_FILE_BYTES, active_verify_tracker, atomic_write_file, display_relative,
		line_hash, read_bounded_utf8, resolve_workspace_path, resolve_workspace_write_path,
		split_file_lines,
	},
};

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

// ── operations ───────────────────────────────────────────────────────────────

/// `replace_item`: replace exactly the source span of the uniquely located item.
fn op_replace_item(
	source: &str,
	args: &RustEditArgs,
) -> Result<AppliedEdit, ToolExecutionError> {
	let item_sel = required_arg(args.item.as_ref(), "item", "replace_item")?;
	let replacement = required_arg(args.replacement.as_ref(), "replacement", "replace_item")?;

	let sel = ItemSel::parse(item_sel)?;
	let parsed = syn::parse_str::<Item>(replacement.trim()).map_err(|e| {
		ToolExecutionError::other(format!(
			"`replacement` does not parse as a complete Rust item: {e}"
		))
	})?;
	if matches!(sel, ItemSel::Method { .. }) && !matches!(parsed, Item::Fn(_)) {
		return Err(ToolExecutionError::other(
			"`replacement` for a `Type::method` selector must be a function/method item"
				.into(),
		));
	}

	let located = locate_item(source, &sel)?;
	let old_desc = line_span_desc(source, located.start, located.end);
	let indent = line_indent(source, located.start).unwrap_or_default();
	let new_text = reindent(replacement, &indent);

	let mut new_source = String::with_capacity(source.len() + new_text.len());
	new_source.push_str(&source[..located.start]);
	new_source.push_str(&new_text);
	new_source.push_str(&source[located.end..]);

	let region_end = located.start + new_text.len();
	let new_desc = line_span_desc(&new_source, located.start, region_end);
	Ok(AppliedEdit {
		summary: format!(
			"replaced {} (source {old_desc} -> new {new_desc})",
			located.label
		),
		new_source,
		new_region: (located.start, region_end),
	})
}

/// `insert_impl_method`: append a validated method into the unique inherent impl.
fn op_insert_impl_method(
	source: &str,
	args: &RustEditArgs,
) -> Result<AppliedEdit, ToolExecutionError> {
	let target = required_arg(
		args.impl_target.as_ref(),
		"impl_target",
		"insert_impl_method",
	)?;
	if !is_rust_ident(target) {
		return Err(ToolExecutionError::other(format!(
			"`impl_target` '{target}' is not a plain type name (no generics, paths, or `::`)"
		)));
	}
	let replacement = required_arg(
		args.replacement.as_ref(),
		"replacement",
		"insert_impl_method",
	)?;
	let name = match syn::parse_str::<Item>(replacement.trim()) {
		Ok(Item::Fn(f)) => f.sig.ident.to_string(),
		Ok(_) => {
			return Err(ToolExecutionError::other(
				"`replacement` must be a function/method item (`fn name(..) { .. }`)".into(),
			));
		}
		Err(e) => {
			return Err(ToolExecutionError::other(format!(
				"`replacement` does not parse as a Rust item: {e}"
			)));
		}
	};

	let mut impls = inherent_impls_for(source, target);
	match impls.len() {
		0 => {
			return Err(ToolExecutionError::other(format!(
				"no inherent `impl {target}` block found in the file (trait impls are not \
				editable by this operation)"
			)));
		}
		1 => {}
		n => {
			return Err(ToolExecutionError::other(format!(
				"ambiguous `impl_target` '{target}': {n} inherent `impl {target}` blocks in \
				this file; edit a file with a single inherent impl"
			)));
		}
	}
	let impl_loc = impls.swap_remove(0);
	let (open, close) = impl_loc.braces.ok_or_else(|| {
		ToolExecutionError::other(format!("`impl {target}` block has no body to insert into"))
	})?;
	let base = open + 1;
	let interior = &source[base..close];
	let inner = scan_items(interior);

	// Reject duplicate methods before computing the splice.
	for it in &inner {
		if let Ok(Item::Fn(f)) = syn::parse_str::<Item>(&interior[it.start..it.end])
			&& f.sig.ident == name
		{
			return Err(ToolExecutionError::other(format!(
				"method `{name}` already exists in `impl {target}` (duplicate insert rejected)"
			)));
		}
	}

	// Append after the last impl item (or just before the closing brace when empty),
	// keeping any trailing comments inside the impl body in place.
	let insert_at = inner.last().map(|it| base + it.end).unwrap_or(close);
	let fallback_indent = line_indent(source, impl_loc.start).map(|i| i + "\t");
	let indent = match inner.first() {
		Some(it) => line_indent(source, base + it.start)
			.or(fallback_indent)
			.unwrap_or_else(|| "\t".into()),
		None => fallback_indent.unwrap_or_else(|| "\t".into()),
	};
	let method_text = reindent(replacement, &indent);

	let mut new_source = String::with_capacity(source.len() + method_text.len() + 8);
	new_source.push_str(&source[..insert_at]);
	new_source.push('\n');
	let region_start = new_source.len();
	new_source.push_str(&method_text);
	let suffix = &source[insert_at..];
	if !suffix.starts_with('\n') {
		new_source.push('\n');
	}
	new_source.push_str(suffix);

	let region_end = region_start + method_text.len();
	let new_desc = line_span_desc(&new_source, region_start, region_end);
	Ok(AppliedEdit {
		summary: format!(
			"inserted method `{name}` into inherent `impl {target}` (new {new_desc})"
		),
		new_source,
		new_region: (region_start, region_end),
	})
}

/// `update_visibility`: rewrite only the visibility token span of the selected item.
fn op_update_visibility(
	source: &str,
	args: &RustEditArgs,
) -> Result<AppliedEdit, ToolExecutionError> {
	let item_sel = required_arg(args.item.as_ref(), "item", "update_visibility")?;
	let vis_raw = required_arg(args.visibility.as_ref(), "visibility", "update_visibility")?;
	let (vis_text, private_target) = parse_visibility_spec(vis_raw)?;
	let vis_text = vis_text.trim().to_string();

	let sel = ItemSel::parse(item_sel)?;
	let located = locate_item(source, &sel)?;
	if matches!(
		parse_item_span(&source[located.start..located.end]),
		Some(Item::Macro(_))
	) {
		return Err(ToolExecutionError::other(format!(
			"{} has no visibility to update (macro item)",
			located.label
		)));
	}

	let lex = Lex::new(source);
	let header = lex.after_attrs(located.start);
	let old_desc = line_span_desc(source, located.start, located.end);

	let (new_source, new_region, summary) = match (lex.vis_span(header), private_target) {
		(Some((vis_start, vis_end)), true) => {
			// Remove the visibility token plus one following whitespace byte.
			let mut after = vis_end;
			if matches!(source.as_bytes().get(after), Some(b' ' | b'\t')) {
				after += 1;
			}
			let mut out = String::with_capacity(source.len());
			out.push_str(&source[..vis_start]);
			out.push_str(&source[after..]);
			let summary = format!(
				"removed visibility from {} (now private; source {old_desc})",
				located.label
			);
			(out, (located.start, vis_start), summary)
		}
		(Some((vis_start, vis_end)), false) => {
			let mut out = String::with_capacity(source.len());
			out.push_str(&source[..vis_start]);
			out.push_str(&vis_text);
			out.push_str(&source[vis_end..]);
			let summary = format!(
				"set visibility of {} to `{vis_text}` (source {old_desc})",
				located.label
			);
			(out, (vis_start, vis_start + vis_text.len()), summary)
		}
		(None, true) => {
			let summary = format!("{} is already private; no change", located.label);
			(source.to_string(), (located.start, located.start), summary)
		}
		(None, false) => {
			let mut out = String::with_capacity(source.len() + vis_text.len() + 1);
			out.push_str(&source[..header]);
			out.push_str(&vis_text);
			out.push(' ');
			out.push_str(&source[header..]);
			let summary = format!(
				"set visibility of {} to `{vis_text}` (source {old_desc})",
				located.label
			);
			(out, (header, header + vis_text.len()), summary)
		}
	};
	Ok(AppliedEdit {
		new_source,
		new_region,
		summary,
	})
}

/// `change_signature`: splice only the function header, preserving the original body.
fn op_change_signature(
	source: &str,
	args: &RustEditArgs,
) -> Result<AppliedEdit, ToolExecutionError> {
	let item_sel = required_arg(args.item.as_ref(), "item", "change_signature")?;
	let sig_raw = required_arg(args.signature.as_ref(), "signature", "change_signature")?;
	let new_header = parse_signature_header(sig_raw)?;

	let sel = ItemSel::parse(item_sel)?;
	let located = locate_fn(source, &sel)?;
	let block_open = located
		.braces
		.ok_or_else(|| {
			ToolExecutionError::other(format!(
				"{} has no brace body to preserve",
				located.label
			))
		})?
		.0;

	let lex = Lex::new(source);
	let header_start = lex.after_attrs(located.start);
	let old_desc = line_span_desc(source, header_start, block_open);

	let header_trim = new_header.trim_end();
	let mut new_source = String::with_capacity(source.len() + new_header.len() + 1);
	new_source.push_str(&source[..header_start]);
	let region_start = new_source.len();
	new_source.push_str(header_trim);
	new_source.push(' ');
	new_source.push_str(&source[block_open..]);

	let region_end = region_start + header_trim.len() + 1;
	let new_desc = line_span_desc(&new_source, region_start, region_end);
	Ok(AppliedEdit {
		summary: format!(
			"replaced signature of {} (source {old_desc} -> new {new_desc}); body, \
			attributes, and surrounding comments preserved",
			located.label
		),
		new_source,
		new_region: (region_start, region_end),
	})
}

/// `create_facade`: add `pub use <spec>;` re-exports without duplicates.
fn op_create_facade(
	source: &str,
	args: &RustEditArgs,
) -> Result<AppliedEdit, ToolExecutionError> {
	let exports = args.exports.as_deref().ok_or_else(|| {
		ToolExecutionError::other("`exports` is required for operation 'create_facade'".into())
	})?;
	if exports.is_empty() {
		return Err(ToolExecutionError::other(
			"`exports` must list at least one re-export spec".into(),
		));
	}

	// Validate and normalize specs; dedupe within the request itself.
	let mut specs: Vec<String> = Vec::new();
	for spec in exports {
		let norm = normalize_export_spec(spec)?;
		if !specs.iter().any(|s| s == &norm) {
			specs.push(norm);
		}
	}

	// Collect existing top-level use statements (canonicalized, vis ignored).
	let mut existing: Vec<String> = Vec::new();
	let mut last_use_end: Option<usize> = None;
	for it in scan_items(source) {
		let text = &source[it.start..it.end];
		let Some(body) = use_statement_body(text) else {
			continue;
		};
		existing.push(body);
		last_use_end = Some(it.end);
	}

	let added: Vec<String> = specs
		.iter()
		.filter(|s| !existing.iter().any(|e| e == *s))
		.cloned()
		.collect();

	if added.is_empty() {
		return Ok(AppliedEdit {
			new_source: source.to_string(),
			new_region: (source.len(), source.len()),
			summary: format!(
				"all {} requested export(s) already present; no changes",
				specs.len()
			),
		});
	}

	let joined = added
		.iter()
		.map(|s| format!("pub use {s};"))
		.collect::<Vec<_>>()
		.join("\n");
	let mut new_source = String::with_capacity(source.len() + joined.len() + 16);
	let region_start;
	if let Some(at) = last_use_end {
		// Insert directly after the last existing use statement.
		new_source.push_str(&source[..at]);
		new_source.push('\n');
		region_start = new_source.len();
		new_source.push_str(&joined);
		let suffix = &source[at..];
		if !suffix.starts_with('\n') {
			new_source.push('\n');
		}
		new_source.push_str(suffix);
	} else {
		// No existing use statements: append at end of file.
		new_source.push_str(source);
		if !source.is_empty() && !source.ends_with('\n') {
			new_source.push('\n');
		}
		region_start = new_source.len();
		new_source.push_str(&joined);
		new_source.push('\n');
	}

	let region_end = region_start + joined.len();
	let new_desc = line_span_desc(&new_source, region_start, region_end);
	let skipped = specs.len() - added.len();
	let skipped_note = if skipped > 0 {
		format!("; {skipped} already present")
	} else {
		String::new()
	};
	Ok(AppliedEdit {
		summary: format!(
			"added {} `pub use` re-export(s) (new {new_desc}){skipped_note}",
			added.len()
		),
		new_source,
		new_region: (region_start, region_end),
	})
}

// ── selection ─────────────────────────────────────────────────────────────────

/// Parsed `item` selector: a top-level item name or `Type::method` inherent-impl pair.
#[derive(Debug, Clone)]
enum ItemSel<'a> {
	Top(&'a str),
	Method { ty: &'a str, method: &'a str },
}

impl<'a> ItemSel<'a> {
	fn parse(raw: &'a str) -> Result<Self, ToolExecutionError> {
		let s = raw.trim();
		if let Some((ty, method)) = s.split_once("::") {
			let (ty, method) = (ty.trim(), method.trim());
			if !is_rust_ident(ty) || !is_rust_ident(method) {
				return Err(ToolExecutionError::other(format!(
					"invalid `item` selector '{s}': expected `Type::method` with plain identifiers"
				)));
			}
			return Ok(Self::Method { ty, method });
		}
		if !is_rust_ident(s) {
			return Err(ToolExecutionError::other(format!(
				"invalid `item` selector '{s}': expected a top-level item name or `Type::method`"
			)));
		}
		Ok(Self::Top(s))
	}
}

/// A uniquely located item with its exact source byte span.
#[derive(Debug, Clone)]
struct LocatedItem {
	start: usize,
	end: usize,
	/// Outermost brace pair inside the item (e.g. fn/mod/impl body), if any.
	braces: Option<(usize, usize)>,
	/// Human label, e.g. "struct `Widget`" or "method `Widget::new`".
	label: String,
}

fn locate_item(source: &str, sel: &ItemSel) -> Result<LocatedItem, ToolExecutionError> {
	match sel {
		ItemSel::Top(name) => locate_top_item(source, name),
		ItemSel::Method { ty, method } => locate_inherent_method(source, ty, method),
	}
}

/// Locate a function/method item (rejecting non-fn selections).
fn locate_fn(source: &str, sel: &ItemSel) -> Result<LocatedItem, ToolExecutionError> {
	let located = locate_item(source, sel)?;
	match parse_item_span(&source[located.start..located.end]) {
		Some(Item::Fn(_)) => Ok(located),
		Some(other) => Err(ToolExecutionError::other(format!(
			"{} is a {} — `change_signature` edits function/method signatures only",
			located.label,
			item_kind(&other)
		))),
		None => Err(ToolExecutionError::other(format!(
			"{} does not re-parse as a Rust item; refusing to edit",
			located.label
		))),
	}
}

fn locate_top_item(source: &str, name: &str) -> Result<LocatedItem, ToolExecutionError> {
	let mut matches: Vec<LocatedItem> = Vec::new();
	for it in scan_items(source) {
		let text = &source[it.start..it.end];
		if let Some(item) = parse_item_span(text)
			&& item_name(&item).as_deref() == Some(name)
		{
			matches.push(LocatedItem {
				start: it.start,
				end: it.end,
				braces: it.braces,
				label: format!("{} `{name}`", item_kind(&item)),
			});
		}
	}
	match matches.len() {
		0 => Err(ToolExecutionError::other(format!(
			"no top-level item named `{name}` found in the file"
		))),
		1 => Ok(matches.swap_remove(0)),
		n => Err(ToolExecutionError::other(format!(
			"ambiguous `item` `{name}`: {n} top-level matches ({})",
			matches
				.iter()
				.map(|m| m.label.clone())
				.collect::<Vec<_>>()
				.join(", ")
		))),
	}
}

fn locate_inherent_method(
	source: &str,
	ty: &str,
	method: &str,
) -> Result<LocatedItem, ToolExecutionError> {
	let mut matches: Vec<LocatedItem> = Vec::new();
	for it in scan_items(source) {
		let text = &source[it.start..it.end];
		let Some(Item::Impl(im)) = parse_item_span(text) else {
			continue;
		};
		if im.trait_.is_some() || inherent_self_type_name(&im).as_deref() != Some(ty) {
			continue;
		}
		let Some((open, close)) = it.braces else {
			continue;
		};
		let base = open + 1;
		let interior = &source[base..close];
		for mit in scan_items(interior) {
			if let Ok(Item::Fn(f)) = parse_item_span(&interior[mit.start..mit.end])
				&& f.sig.ident == method
			{
				matches.push(LocatedItem {
					start: base + mit.start,
					end: base + mit.end,
					braces: mit.braces.map(|(o, c)| (base + o, base + c)),
					label: format!("method `{ty}::{method}`"),
				});
			}
		}
	}
	match matches.len() {
		0 => Err(ToolExecutionError::other(format!(
			"no inherent-impl method `{ty}::{method}` found (trait impls and trait \
			definitions are not editable by this operation)"
		))),
		1 => Ok(matches.swap_remove(0)),
		n => Err(ToolExecutionError::other(format!(
			"ambiguous `item` `{ty}::{method}`: {n} matches across inherent impl blocks"
		))),
	}
}

/// All inherent (non-trait) `impl` blocks whose self type ends in `ty`.
fn inherent_impls_for(source: &str, ty: &str) -> Vec<LocatedItem> {
	let mut out = Vec::new();
	for it in scan_items(source) {
		let text = &source[it.start..it.end];
		if let Some(Item::Impl(im)) = parse_item_span(text)
			&& im.trait_.is_none()
			&& inherent_self_type_name(&im).as_deref() == Some(ty)
		{
			out.push(LocatedItem {
				start: it.start,
				end: it.end,
				braces: it.braces,
				label: format!("impl `{ty}`"),
			});
		}
	}
	out
}

/// Last path segment of an inherent impl's self type (e.g. `Widget` for `impl Widget`).
fn inherent_self_type_name(im: &syn::ItemImpl) -> Option<String> {
	match im.self_ty.as_ref() {
		syn::Type::Path(tp) if tp.qself.is_none() => {
			tp.path.segments.last().map(|s| s.ident.to_string())
		}
		_ => None,
	}
}

fn parse_item_span(text: &str) -> Option<Item> {
	syn::parse_str::<Item>(text).ok()
}

/// Declared name of a top-level item (None for `use`/`impl`/`extern` blocks/verbatim).
fn item_name(item: &Item) -> Option<String> {
	Some(match item {
		Item::Fn(f) => f.sig.ident.to_string(),
		Item::Struct(s) => s.ident.to_string(),
		Item::Enum(e) => e.ident.to_string(),
		Item::Union(u) => u.ident.to_string(),
		Item::Trait(t) => t.ident.to_string(),
		Item::TraitAlias(t) => t.ident.to_string(),
		Item::Type(t) => t.ident.to_string(),
		Item::Mod(m) => m.ident.to_string(),
		Item::Const(c) => c.ident.to_string(),
		Item::Static(s) => s.ident.to_string(),
		Item::ExternCrate(e) => e.ident.to_string(),
		_ => return None,
	})
}

fn item_kind(item: &Item) -> &'static str {
	match item {
		Item::Fn(_) => "fn",
		Item::Struct(_) => "struct",
		Item::Enum(_) => "enum",
		Item::Union(_) => "union",
		Item::Trait(_) => "trait",
		Item::TraitAlias(_) => "trait alias",
		Item::Type(_) => "type alias",
		Item::Mod(_) => "mod",
		Item::Const(_) => "const",
		Item::Static(_) => "static",
		Item::Use(_) => "use",
		Item::Impl(_) => "impl",
		Item::ForeignMod(_) => "extern block",
		Item::ExternCrate(_) => "extern crate",
		_ => "item",
	}
}

// ── signature parsing ─────────────────────────────────────────────────────────

/// Extract the verbatim replacement header from a `signature` argument. Accepts either
/// a bare signature (optionally with a leading visibility) or a complete function
/// item (whose body is discarded; only the header is spliced).
fn parse_signature_header(raw: &str) -> Result<String, ToolExecutionError> {
	let text = raw.trim();
	if text.is_empty() {
		return Err(ToolExecutionError::other(
			"`signature` must not be empty".into(),
		));
	}
	let lex = Lex::new(text);
	let header_start = lex.after_attrs(0);

	// Complete function/method item form: header = source up to the body brace.
	let items = scan_items(text);
	if let Some(brace_item) = items.iter().find(|it| it.braces.is_some()) {
		let open = brace_item.braces.expect("is_some").0;
		if open <= header_start || syn::parse_str::<syn::ItemFn>(text).is_err() {
			return Err(ToolExecutionError::other(
				"`signature` with a body must be a complete function/method item".into(),
			));
		}
		let header = text[header_start..open].trim_end();
		validate_signature_header(header)?;
		return Ok(header.to_string());
	}

	// Bare signature form (leading visibility allowed, attributes dropped).
	let header = text[header_start..].trim();
	validate_signature_header(header)?;
	Ok(header.to_string())
}

/// Validate that `header` (after optional outer attributes/visibility) parses as a
/// complete `syn::Signature`.
fn validate_signature_header(header: &str) -> Result<(), ToolExecutionError> {
	let lex = Lex::new(header);
	let start = lex.after_attrs(0);
	let start = lex.vis_span(start).map(|(_, end)| end).unwrap_or(start);
	let rest = header[start..].trim_start();
	syn::parse_str::<syn::Signature>(rest).map_err(|e| {
		ToolExecutionError::other(format!(
			"`signature` does not parse as a function signature: {e}"
		))
	})?;
	Ok(())
}

// ── facade spec parsing ───────────────────────────────────────────────────────

/// Validate a simple re-export spec and return its whitespace-normalized form.
fn normalize_export_spec(spec: &str) -> Result<String, ToolExecutionError> {
	let s = spec.trim();
	if s.is_empty() {
		return Err(ToolExecutionError::other(
			"`exports` entries must be non-empty re-export specs (e.g. 'alpha::Widget as Wid')".into(),
		));
	}
	if s.contains(['{', '}', '*']) {
		return Err(ToolExecutionError::other(format!(
			"`exports` entry '{s}' is not a simple re-export spec: no brace groups or globs; \
			list each item separately"
		)));
	}
	let probe = format!("pub use {s};");
	if let Err(e) = syn::parse_str::<syn::ItemUse>(&probe) {
		return Err(ToolExecutionError::other(format!(
			"`exports` entry '{s}' is not a valid re-export spec: {e}"
		)));
	}
	Ok(collapse_ws(s))
}

/// Canonical body of an existing `use`/`pub use` statement (or None for other text).
fn use_statement_body(item_text: &str) -> Option<String> {
	let lex = Lex::new(item_text);
	let after_attrs = lex.after_attrs(0);
	let after_vis = lex
		.vis_span(after_attrs)
		.map(|(_, end)| end)
		.unwrap_or(after_attrs);
	let bytes = item_text.as_bytes();
	if !item_text[after_vis..].starts_with("use")
		|| is_ident_byte(*bytes.get(after_vis + 3).unwrap_or(&b' '))
	{
		return None;
	}
	let mut body = item_text[after_vis + 3..].trim();
	body = body.strip_suffix(';').unwrap_or(body).trim();
	Some(collapse_ws(body))
}

fn collapse_ws(s: &str) -> String {
	s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Validate a `visibility` argument, returning `(text, is_private)`.
fn parse_visibility_spec(raw: &str) -> Result<(String, bool), ToolExecutionError> {
	let s = raw.trim();
	if s == "private" {
		return Ok((String::new(), true));
	}
	match syn::parse_str::<Visibility>(s) {
		Ok(Visibility::Inherited) => Err(ToolExecutionError::other(
			"`visibility` must be 'private', 'pub', 'pub(crate)', 'pub(super)', or \
			'pub(in <path>)'"
				.into(),
		)),
		Ok(_) => Ok((s.to_string(), false)),
		Err(e) => Err(ToolExecutionError::other(format!(
			"invalid `visibility` '{s}': {e} (expected 'private', 'pub', 'pub(crate)', \
			'pub(super)', or 'pub(in <path>)')"
		))),
	}
}

// ── lexical scanner ───────────────────────────────────────────────────────────

/// A lexically scanned top-level item with its exact source byte span.
///
/// Spans start at the first active-code byte (outer attributes included, comments
/// excluded) and end just past the terminating `;` or `}`.
#[derive(Debug, Clone)]
struct ScanItem {
	start: usize,
	end: usize,
	/// Outermost brace pair inside the item (fn/mod/impl/enum body), if any.
	braces: Option<(usize, usize)>,
	/// Item terminated by `;` (rather than a brace).
	semi: bool,
}

/// Scan the balanced top-level items of `text`, skipping comments, strings, char
/// literals, and leading inner attributes (`#![...]`). Offsets are byte positions into
/// `text` and are UTF-8 char boundaries by construction.
fn scan_items(text: &str) -> Vec<ScanItem> {
	let lex = Lex::new(text);
	let bytes = text.as_bytes();
	let scan_from = lex.after_inner_attrs(0);

	let mut items: Vec<ScanItem> = Vec::new();
	let mut start: Option<usize> = None;
	let mut depth = 0usize;
	let mut open_brace: Option<usize> = None;
	let mut close_brace: Option<usize> = None;

	for &(rlo, rhi) in &lex.ranges {
		let mut p = rlo.max(scan_from);
		while p < rhi {
			match bytes[p] {
				b'{' => {
					start.get_or_insert(p);
					if depth == 0 && open_brace.is_none() {
						open_brace = Some(p);
					}
					depth += 1;
				}
				b'}' => {
					start.get_or_insert(p);
					if depth > 0 {
						depth -= 1;
						if depth == 0 && open_brace.is_some() && close_brace.is_none() {
							close_brace = Some(p);
						}
					}
					if depth == 0 {
						items.push(ScanItem {
							start: start.take().unwrap_or(p),
							end: p + 1,
							braces: open_brace.zip(close_brace),
							semi: false,
						});
						open_brace = None;
						close_brace = None;
					}
				}
				b';' if depth == 0 => {
					items.push(ScanItem {
						start: start.take().unwrap_or(p),
						end: p + 1,
						braces: open_brace.zip(close_brace),
						semi: true,
					});
					open_brace = None;
					close_brace = None;
				}
				_ => {
					start.get_or_insert(p);
				}
			}
			p += 1;
		}
	}
	merge_trailing_semis(items, bytes)
}

/// Merge a brace-terminated item directly followed by a lone `;` (e.g. `use a::{b};`,
/// `foo!{..};`) into a single `;`-terminated item so spans stay whole.
fn merge_trailing_semis(mut items: Vec<ScanItem>, bytes: &[u8]) -> Vec<ScanItem> {
	let mut merged: Vec<ScanItem> = Vec::with_capacity(items.len());
	for it in items.drain(..) {
		if let Some(last) = merged.last_mut()
			&& !last.semi
			&& last.braces.is_some()
			&& it.end == it.start + 1
			&& bytes[it.start] == b';'
		{
			last.end = it.end;
			last.semi = true;
			continue;
		}
		merged.push(it);
	}
	merged
}

/// Comment- and string-aware code-position helpers over one text slice.
struct Lex<'a> {
	text: &'a str,
	ranges: Vec<(usize, usize)>,
}

impl<'a> Lex<'a> {
	fn new(text: &'a str) -> Self {
		Self {
			text,
			ranges: rust_code_byte_ranges(text),
		}
	}

	/// First active-code byte at/after `from` (None if only comments/whitespace follow).
	fn next(&self, from: usize) -> Option<usize> {
		for &(lo, hi) in &self.ranges {
			if hi <= from {
				continue;
			}
			let p = lo.max(from);
			if p < hi {
				return Some(p);
			}
		}
		None
	}

	/// Byte offset just past the matching closer for the opener at `open_pos`.
	fn balanced_close(&self, open_pos: usize, open: u8, close: u8) -> Option<usize> {
		let bytes = self.text.as_bytes();
		let mut depth = 1usize;
		let mut p = open_pos;
		loop {
			p = self.next(p + 1)?;
			match bytes[p] {
				b if b == open => depth += 1,
				b if b == close => {
					depth -= 1;
					if depth == 0 {
						return Some(p + 1);
					}
				}
				_ => {}
			}
		}
	}

	/// First active-code byte after any leading *inner* attributes (`#![...]`), which are
	/// file/block prefixes and never part of an item span.
	fn after_inner_attrs(&self, from: usize) -> usize {
		let bytes = self.text.as_bytes();
		let mut p = from;
		while let Some(q) = self.next(p) {
			if bytes[q] != b'#' {
				return q;
			}
			// Inner attribute: `#![...]` (outer `#[...]` attributes stay part of the item).
			let Some(bang) = self.next(q + 1).filter(|&r| bytes[r] == b'!') else {
				return q;
			};
			let Some(open) = self.next(bang + 1).filter(|&s| bytes[s] == b'[') else {
				return q;
			};
			let Some(end) = self.balanced_close(open, b'[', b']') else {
				return q;
			};
			p = end;
		}
		p
	}

	/// First active-code byte after any leading outer attributes (`#[...]`).
	fn after_attrs(&self, from: usize) -> usize {
		let bytes = self.text.as_bytes();
		let mut p = from;
		loop {
			let Some(q) = self.next(p) else {
				return p;
			};
			if bytes[q] != b'#' {
				return q;
			}
			// `#[...]` (or `#![...]`) attribute group.
			let open = match self.next(q + 1) {
				Some(r) if bytes[r] == b'[' => r,
				Some(r) if bytes[r] == b'!' => match self.next(r + 1) {
					Some(s) if bytes[s] == b'[' => s,
					_ => return q,
				},
				_ => return q,
			};
			let Some(end) = self.balanced_close(open, b'[', b']') else {
				return q;
			};
			p = end;
		}
	}

	/// Source span of a leading `pub`/`pub(...)` visibility at/after `from`.
	fn vis_span(&self, from: usize) -> Option<(usize, usize)> {
		let bytes = self.text.as_bytes();
		let p = self.next(from)?;
		if !self.text[p..].starts_with("pub") {
			return None;
		}
		let end = p + 3;
		if is_ident_byte(*bytes.get(end).unwrap_or(&b' ')) {
			return None;
		}
		if let Some(q) = self.next(end)
			&& bytes[q] == b'('
			&& let Some(close) = self.balanced_close(q, b'(', b')')
		{
			return Some((p, close));
		}
		Some((p, end))
	}
}

// ── text helpers ─────────────────────────────────────────────────────────────

fn required_arg(
	value: Option<&String>,
	field: &str,
	op: &str,
) -> Result<&str, ToolExecutionError> {
	let s = value.map(|v| v.trim()).unwrap_or("");
	if s.is_empty() {
		return Err(ToolExecutionError::other(format!(
			"`{field}` is required for operation '{op}'"
		)));
	}
	Ok(s)
}

/// Plain Rust identifier check (ASCII letters/underscores, no leading digit).
fn is_rust_ident(s: &str) -> bool {
	let b = s.as_bytes();
	if b.is_empty() || (!b[0].is_ascii_alphabetic() && b[0] != b'_') {
		return false;
	}
	b[1..].iter().all(|&c| is_ident_byte(c))
}

/// Re-emit `raw` at `indent`: strip the common leading whitespace of its lines and
/// prefix every non-empty line with `indent`, preserving internal line structure.
fn reindent(raw: &str, indent: &str) -> String {
	let trimmed = raw.trim();
	if trimmed.is_empty() {
		return String::new();
	}
	let lines: Vec<&str> = trimmed.split('\n').map(|l| l.trim_end()).collect();
	let mut common = usize::MAX;
	for l in &lines {
		if !l.trim().is_empty() {
			common = common.min(l.len() - l.trim_start().len());
		}
	}
	let common = if common == usize::MAX { 0 } else { common };

	let mut out = String::with_capacity(trimmed.len() + indent.len() * lines.len());
	for (i, l) in lines.iter().enumerate() {
		if i > 0 {
			out.push('\n');
		}
		if !l.trim().is_empty() {
			out.push_str(indent);
			let ws = l.len() - l.trim_start().len();
			out.push_str(&l[common.min(ws)..]);
		}
	}
	out
}

/// Leading whitespace prefix of the line containing `byte`, or None when the line has
/// non-whitespace content before `byte`.
fn line_indent(text: &str, byte: usize) -> Option<String> {
	let bytes = text.as_bytes();
	let mut s = byte.min(bytes.len());
	while s > 0 && bytes[s - 1] != b'\n' {
		s -= 1;
	}
	let mut e = s;
	while e < byte && (bytes[e] == b' ' || bytes[e] == b'\t') {
		e += 1;
	}
	if e != byte {
		return None;
	}
	Some(text[s..byte].to_string())
}

/// 1-based line of `byte` within `text`.
fn line_of(text: &str, byte: usize) -> usize {
	let b = byte.min(text.len());
	1 + text.as_bytes()[..b].iter().filter(|&&c| c == b'\n').count()
}

/// `"line N"` or `"lines N-M"` description for a byte span.
fn line_span_desc(text: &str, start: usize, end: usize) -> String {
	let lo = line_of(text, start);
	let hi = line_of(text, end.saturating_sub(1).max(start));
	if lo == hi {
		format!("line {lo}")
	} else {
		format!("lines {lo}-{hi}")
	}
}

/// 64-bit FNV-1a checksum (same scheme as `code_context` file revisions).
fn fnv1a64(bytes: &[u8]) -> u64 {
	let mut h: u64 = 0xcbf2_9ce4_8422_2325;
	for &b in bytes {
		h ^= b as u64;
		h = h.wrapping_mul(0x0100_0193);
	}
	h
}

/// Short stable per-file revision ID derived from the full content bytes.
fn content_revision(content: &str) -> String {
	format!("{:08x}", fnv1a64(content.as_bytes()))
}

/// `LINE#HASH|text` anchor for the line containing `byte`.
fn anchor_of(text: &str, byte: usize) -> Option<String> {
	let line = line_of(text, byte);
	let line_text = split_file_lines(text).lines.get(line.checked_sub(1)?)?;
	Some(format!("{}#{}|{}", line, line_hash(line_text), line_text))
}

/// Char-safe bounded clipping for dry-run diff previews.
fn clip_diff(text: &str, max_chars: usize) -> String {
	let total = text.chars().count();
	if total <= max_chars {
		return text.to_string();
	}
	let mut cut = max_chars;
	while cut > 0 && !text.is_char_boundary(cut) {
		cut -= 1;
	}
	format!(
		"{}\n… +{} more diff chars elided",
		&text[..cut],
		total - cut
	)
}

/// Render the tool report (compact or full, dry-run or real).
#[allow(clippy::too_many_arguments)]
fn render_outcome(
	op: Operation,
	rel: &str,
	summary: &str,
	anchor: Option<&str>,
	dry_run: bool,
	new_rev: &str,
	diff: Option<&str>,
	compact: bool,
) -> String {
	let label = op.label();
	let mode = if dry_run { "dry run, " } else { "" };
	let head = format!("rust_edit ({mode}{label}): {rel}");
	if compact {
		if dry_run {
			return format!("{head} — {summary} (new revision {new_rev}; no files written)");
		}
		return format!("{head} — {summary} (revision {new_rev})");
	}
	let mut out = format!("{head}\n- {summary}\n");
	if let Some(diff) = diff.filter(|d| !d.is_empty()) {
		let clipped = clip_diff(diff, MAX_DIFF_CHARS);
		out.push_str(&clipped);
		if !out.ends_with('\n') {
			out.push('\n');
		}
	}
	if dry_run {
		out.push_str(&format!(
			"new revision: {new_rev}\ndry run: no files were written\n"
		));
	} else {
		out.push_str(&format!("revision: {new_rev}\n"));
		if let Some(anchor) = anchor {
			out.push_str(&format!("anchor: {anchor}\n"));
		}
	}
	out
}

// ── tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
	use super::{RustEditArgs, content_revision, rust_edit_exec};
	use crate::loop_v1::tools::workspace::{SwarmTaskContext, TaskScope, with_task_workspace};
	use std::{
		fs,
		path::{Path, PathBuf},
		sync::atomic::{AtomicU64, Ordering},
		time::{SystemTime, UNIX_EPOCH},
	};

	static NEXT_WS_ID: AtomicU64 = AtomicU64::new(1);

	/// RAII temp workspace (outside the host checkout) removed on drop.
	struct TempWs(PathBuf);

	impl TempWs {
		fn new(tag: &str) -> Self {
			let nanos = SystemTime::now()
				.duration_since(UNIX_EPOCH)
				.expect("clock")
				.as_nanos();
			let id = NEXT_WS_ID.fetch_add(1, Ordering::Relaxed);
			let dir = std::env::temp_dir().join(format!(
				"rse_{tag}_{}_{}_{id}",
				std::process::id(),
				nanos
			));
			fs::create_dir_all(&dir).expect("create temp workspace");
			TempWs(dir)
		}

		fn write(&self, rel: &str, content: &str) {
			let p = self.0.join(rel);
			fs::create_dir_all(p.parent().expect("parent")).expect("mkdir");
			fs::write(p, content).expect("write fixture");
		}

		fn read(&self, rel: &str) -> String {
			fs::read_to_string(self.0.join(rel)).expect("read fixture")
		}

		fn path(&self) -> &Path {
			&self.0
		}
	}

	impl Drop for TempWs {
		fn drop(&mut self) {
			let _ = fs::remove_dir_all(&self.0);
		}
	}

	fn args(op: &str, file: &str) -> RustEditArgs {
		RustEditArgs {
			operation: op.to_string(),
			file: file.to_string(),
			item: None,
			replacement: None,
			impl_target: None,
			visibility: None,
			signature: None,
			exports: None,
			dry_run: None,
			expected_revision: None,
			compact: None,
		}
	}

	fn ctx_for(ws: &TempWs) -> SwarmTaskContext {
		SwarmTaskContext::new_root(1, 4)
			.with_worktree(ws.path().canonicalize_plain().expect("canon"))
	}

	const FX_MAIN: &str = "\
//! Widget module docs.
use std::fmt;

/// A widget.
#[derive(Clone)]
pub struct Widget {
\tpub size: u32,
}

impl Widget {
\tpub fn new(size: u32) -> Widget {
\t\tWidget { size }
\t}

\tfn secret(&self) -> &'static str {
\t\t\"brace { inside }\"
\t}
}

#[inline]
pub fn helper(x: u8) -> u32 {
\t(x as u32) + 1
}

pub fn widget_label(w: &Widget) -> String {
\tformat!(\"widget-{}\", w.size) // comment with } brace
}
";

	#[test]
	fn replace_item_replaces_exact_struct_span() {
		let ws = TempWs::new("replace");
		ws.write("src/widget.rs", FX_MAIN);
		let rev = content_revision(FX_MAIN);

		with_task_workspace(ctx_for(&ws), async {
			let mut a = args("replace_item", "src/widget.rs");
			a.item = Some("Widget".into());
			a.replacement = Some(
				"#[derive(Clone, Debug)]\npub struct Widget {\n\tpub size: u32,\n\tpub label: \
				&'static str,\n}"
					.into(),
			);
			a.expected_revision = Some(rev);
			let out = rust_edit_exec(a).unwrap();

			let new = ws.read("src/widget.rs");
			assert!(new.contains("/// A widget."));
			assert!(new.contains("#[derive(Clone, Debug)]\npub struct Widget {"));
			assert!(!new.contains("#[derive(Clone)]\npub struct Widget"));
			// Everything outside the replaced span is byte-identical.
			for kept in [
				"use std::fmt;",
				"impl Widget {",
				"pub fn helper(x: u8) -> u32 {",
				"\tformat!(\"widget-{}\", w.size) // comment with } brace",
				"\"brace { inside }\"",
			] {
				assert!(new.contains(kept), "lost: {kept}");
			}
			assert_eq!(new.matches("pub struct Widget").count(), 2); // struct + impl header
			syn::parse_file(&new).expect("edited file parses");
			assert!(out.contains("replaced struct `Widget`"), "{out}");
			assert!(out.contains("revision: "), "{out}");
			assert!(out.contains("anchor: "), "{out}");
			assert!(out.contains("[verify: "), "{out}");
		})
		.await;
	}

	#[tokio::test]
	async fn replace_item_method_span() {
		let ws = TempWs::new("replace_m");
		ws.write("src/widget.rs", FX_MAIN);

		with_task_workspace(ctx_for(&ws), async {
			let mut a = args("replace_item", "src/widget.rs");
			a.item = Some("Widget::new".into());
			a.replacement = Some(
				"pub fn new(size: u32) -> Widget {\n\t\tWidget { size, label: \"\" }\n\t}"
					.into(),
			);
			let out = rust_edit_exec(a).unwrap();
			assert!(out.contains("replaced method `Widget::new`"), "{out}");

			let new = ws.read("src/widget.rs");
			assert!(new.contains("Widget { size, label: \"\" }"));
			assert!(new.contains("fn secret(&self) -> &'static str {"));
			assert!(!new.contains("Widget { size }\n\t}"));
			syn::parse_file(&new).expect("edited file parses");
		})
		.await;
	}

	#[tokio::test]
	async fn dry_run_returns_diff_and_writes_nothing() {
		let ws = TempWs::new("dry");
		ws.write("src/widget.rs", FX_MAIN);

		with_task_workspace(ctx_for(&ws), async {
			let mut a = args("replace_item", "src/widget.rs");
			a.item = Some("helper".into());
			a.replacement = Some("pub fn helper(_x: u8) -> u32 {\n\t0\n}".into());
			a.dry_run = Some(true);
			let out = rust_edit_exec(a).unwrap();

			assert_eq!(ws.read("src/widget.rs"), FX_MAIN, "dry run must not write");
			assert!(
				out.contains("rust_edit (dry run, replace_item): src/widget.rs"),
				"{out}"
			);
			assert!(out.contains("would not parse").eq(&false)); // (noop; placeholder for readability)
			assert!(out.contains("--- a/src/widget.rs"), "{out}");
			assert!(out.contains("@@"), "{out}");
			assert!(out.contains("new revision: "), "{out}");
			assert!(out.contains("dry run: no files were written"), "{out}");
			assert!(!out.contains("anchor: "), "{out}");
			assert!(!out.contains("[verify: "), "{out}");
		})
		.await;
	}

	#[tokio::test]
	async fn stale_expected_revision_rejected_without_write() {
		let ws = TempWs::new("stale");
		ws.write("src/widget.rs", FX_MAIN);

		with_task_workspace(ctx_for(&ws), async {
			let mut a = args("replace_item", "src/widget.rs");
			a.item = Some("Widget".into());
			a.replacement = Some("pub struct Widget {\n\tpub size: u32,\n}".into());
			a.expected_revision = Some("deadbeef".into());
			let err = rust_edit_exec(a).unwrap_err().to_string();
			assert!(err.contains("stale `expected_revision`"), "{err}");
			assert_eq!(ws.read("src/widget.rs"), FX_MAIN);

			// Matching revision proceeds.
			let mut a = args("replace_item", "src/widget.rs");
			a.item = Some("Widget".into());
			a.replacement = Some("pub struct Widget {\n\tpub size: u32,\n}".into());
			a.expected_revision = Some(content_revision(FX_MAIN));
			assert!(rust_edit_exec(a).is_ok());
			assert_ne!(ws.read("src/widget.rs"), FX_MAIN);
		})
		.await;
	}

	#[tokio::test]
	async fn missing_and_ambiguous_items_rejected() {
		let ws = TempWs::new("ambig");
		ws.write("src/widget.rs", FX_MAIN);
		ws.write("src/dup.rs", "pub struct Dup {}\n\npub fn Dup() {}\n");

		with_task_workspace(ctx_for(&ws), async {
			let mut a = args("replace_item", "src/widget.rs");
			a.item = Some("Missing".into());
			a.replacement = Some("pub fn missing() {}".into());
			let err = rust_edit_exec(a).unwrap_err().to_string();
			assert!(err.contains("no top-level item named `Missing`"), "{err}");

			let mut a = args("update_visibility", "src/widget.rs");
			a.item = Some("Widget::nope".into());
			a.visibility = Some("pub".into());
			let err = rust_edit_exec(a).unwrap_err().to_string();
			assert!(
				err.contains("no inherent-impl method `Widget::nope`"),
				"{err}"
			);

			let mut a = args("update_visibility", "src/dup.rs");
			a.item = Some("Dup".into());
			a.visibility = Some("pub(crate)".into());
			let err = rust_edit_exec(a).unwrap_err().to_string();
			assert!(err.contains("ambiguous"), "{err}");
			assert!(err.contains("struct `Dup`"), "{err}");
			assert!(err.contains("fn `Dup`"), "{err}");

			let a = args("replace_item", "src/dup.rs");
			// unchanged fixtures
			assert_eq!(
				ws.read("src/dup.rs"),
				"pub struct Dup {}\n\npub fn Dup() {}\n"
			);
			let _ = a;
		})
		.await;
	}

	#[tokio::test]
	async fn malformed_replacements_rejected_without_write() {
		let ws = TempWs::new("malformed");
		ws.write("src/widget.rs", FX_MAIN);

		with_task_workspace(ctx_for(&ws), async {
			let mut a = args("replace_item", "src/widget.rs");
			a.item = Some("Widget".into());
			a.replacement = Some("pub struct Broken {".into());
			assert!(
				rust_edit_exec(a.clone())
					.unwrap_err()
					.to_string()
					.contains("does not parse")
			);

			let mut a = args("change_signature", "src/widget.rs");
			a.item = Some("helper".into());
			a.signature = Some("fn helper(x: u8) -> (".into());
			assert!(
				rust_edit_exec(a.clone())
					.unwrap_err()
					.to_string()
					.contains("function signature")
			);

			let mut a = args("update_visibility", "src/widget.rs");
			a.item = Some("helper".into());
			a.visibility = Some("banana".into());
			assert!(
				rust_edit_exec(a.clone())
					.unwrap_err()
					.to_string()
					.contains("invalid `visibility`")
			);

			let mut a = args("insert_impl_method", "src/widget.rs");
			a.impl_target = Some("Widget".into());
			a.replacement = Some("pub fn broken( {".into());
			assert!(
				rust_edit_exec(a.clone())
					.unwrap_err()
					.to_string()
					.contains("does not parse")
			);

			let mut a = args("create_facade", "src/widget.rs");
			a.exports = Some(vec!["alpha::{A, B}".into()]);
			assert!(
				rust_edit_exec(a.clone())
					.unwrap_err()
					.to_string()
					.contains("simple re-export")
			);

			// None of the failures wrote anything.
			assert_eq!(ws.read("src/widget.rs"), FX_MAIN);
		})
		.await;
	}

	#[tokio::test]
	async fn insert_impl_method_indents_and_rejects_duplicates() {
		let ws = TempWs::new("insert");
		ws.write("src/widget.rs", FX_MAIN);

		with_task_workspace(ctx_for(&ws), async {
			let mut a = args("insert_impl_method", "src/widget.rs");
			a.impl_target = Some("Widget".into());
			a.replacement = Some("pub fn area(&self) -> u32 {\n\tself.size\n}".into());
			let out = rust_edit_exec(a).unwrap();
			assert!(out.contains("inserted method `area`"), "{out}");

			let new = ws.read("src/widget.rs");
			assert!(
				new.contains("\n\tpub fn area(&self) -> u32 {\n\t\tself.size\n\t}\n}"),
				"{new}"
			);
			// Comments/strings inside the impl body survive byte-identically.
			assert!(new.contains("\"brace { inside }\""));
			syn::parse_file(&new).expect("edited file parses");

			// Duplicate method rejected.
			let mut dup = args("insert_impl_method", "src/widget.rs");
			dup.impl_target = Some("Widget".into());
			dup.replacement = Some("fn area(&self) -> u32 {\n\tself.size\n}".into());
			let err = rust_edit_exec(dup).unwrap_err().to_string();
			assert!(err.contains("method `area` already exists"), "{err}");
		})
		.await;
	}

	#[tokio::test]
	async fn insert_impl_method_empty_body_ambiguous_and_missing() {
		let ws = TempWs::new("insert_edge");
		ws.write("src/empty.rs", "pub struct Empty {}\n\nimpl Empty {}\n");
		ws.write(
			"src/twin.rs",
			"pub struct Twin {}\n\nimpl Twin {}\n\nimpl Twin {}\n",
		);

		with_task_workspace(ctx_for(&ws), async {
			let mut a = args("insert_impl_method", "src/empty.rs");
			a.impl_target = Some("Empty".into());
			a.replacement = Some("pub fn ping() -> bool {\n\t\ttrue\n\t}".into());
			rust_edit_exec(a).unwrap();
			assert_eq!(
				ws.read("src/empty.rs"),
				"pub struct Empty {}\n\nimpl Empty {\n\tpub fn ping() -> bool {\n\t\ttrue\n\t\
				}\n}\n"
			);

			let mut a = args("insert_impl_method", "src/twin.rs");
			a.impl_target = Some("Twin".into());
			a.replacement = Some("pub fn id() -> u8 {\n\t0\n}".into());
			let err = rust_edit_exec(a).unwrap_err().to_string();
			assert!(err.contains("ambiguous `impl_target`"), "{err}");

			let mut a = args("insert_impl_method", "src/twin.rs");
			a.impl_target = Some("Missing".into());
			a.replacement = Some("pub fn id() -> u8 {\n\t0\n}".into());
			let err = rust_edit_exec(a).unwrap_err().to_string();
			assert!(err.contains("no inherent `impl Missing`"), "{err}");
		})
		.await;
	}

	#[tokio::test]
	async fn update_visibility_forms() {
		let ws = TempWs::new("vis");
		ws.write("src/widget.rs", FX_MAIN);

		with_task_workspace(ctx_for(&ws), async {
			// Replace existing `pub` span only.
			let mut a = args("update_visibility", "src/widget.rs");
			a.item = Some("Widget".into());
			a.visibility = Some("pub(crate)".into());
			let out = rust_edit_exec(a).unwrap();
			assert!(
				out.contains("set visibility of struct `Widget` to `pub(crate)`"),
				"{out}"
			);
			let new = ws.read("src/widget.rs");
			assert!(new.contains("#[derive(Clone)]\npub(crate) struct Widget {"));
			assert_eq!(new.replace("pub(crate) struct", "pub struct"), FX_MAIN);

			// `pub` -> `private` removes the token (attrs kept).
			let mut a = args("update_visibility", "src/widget.rs");
			a.item = Some("helper".into());
			a.visibility = Some("private".into());
			rust_edit_exec(a).unwrap();
			let new = ws.read("src/widget.rs");
			assert!(new.contains("#[inline]\nfn helper(x: u8) -> u32 {"));
			assert!(!new.contains("pub fn helper"));

			// Restricted `pub(in ..)` validated and inserted on an inherited-vis method.
			let mut a = args("update_visibility", "src/widget.rs");
			a.item = Some("Widget::secret".into());
			a.visibility = Some("pub(in crate::inner)".into());
			rust_edit_exec(a).unwrap();
			let new = ws.read("src/widget.rs");
			assert!(new.contains("\tpub(in crate::inner) fn secret(&self)"));
			syn::parse_file(&new).expect("edited file parses");

			// Already-private method with `private` is a no-op.
			let mut a = args("update_visibility", "src/widget.rs");
			a.item = Some("helper".into());
			a.visibility = Some("private".into());
			let out = rust_edit_exec(a).unwrap();
			assert!(out.contains("already private"), "{out}");
		})
		.await;
	}

	#[tokio::test]
	async fn change_signature_preserves_body_attrs_comments() {
		let ws = TempWs::new("sig");
		ws.write("src/widget.rs", FX_MAIN);

		with_task_workspace(ctx_for(&ws), async {
			// Bare-signature form: only the header is spliced; body + trailing comment kept.
			let mut a = args("change_signature", "src/widget.rs");
			a.item = Some("widget_label".into());
			a.signature =
				Some("pub fn widget_label(w: &Widget, prefix: &str) -> String".into());
			let out = rust_edit_exec(a).unwrap();
			assert!(
				out.contains("replaced signature of fn `widget_label`"),
				"{out}"
			);

			let new = ws.read("src/widget.rs");
			assert!(new.contains(
				"pub fn widget_label(w: &Widget, prefix: &str) -> String {\n\t\
				format!(\"widget-{}\", w.size) // comment with } brace\n}"
			));
			syn::parse_file(&new).expect("edited file parses");

			// Complete function item form: header spliced, ORIGINAL body kept, provided
			// body discarded, original attributes preserved.
			let mut a = args("change_signature", "src/widget.rs");
			a.item = Some("helper".into());
			a.signature =
				Some("#[inline]\npub fn helper(x: u8) -> u16 {\n\twhatever()\n}".into());
			rust_edit_exec(a).unwrap();
			let new = ws.read("src/widget.rs");
			assert!(
				new.contains("#[inline]\npub fn helper(x: u8) -> u16 {\n\t(x as u32) + 1\n}")
			);
			assert!(!new.contains("whatever()"));
			assert_eq!(
				new.matches("#\\[inline\\]").count(),
				new.matches("#[inline]").count()
			);

			// Method signature change through the impl selector.
			let mut a = args("change_signature", "src/widget.rs");
			a.item = Some("Widget::secret".into());
			a.signature = Some("pub fn secret(&self) -> &'static str".into());
			rust_edit_exec(a).unwrap();
			let new = ws.read("src/widget.rs");
			assert!(new.contains(
				"\tpub fn secret(&self) -> &'static str {\n\t\t\"brace { inside }\"\n\t}"
			));
			syn::parse_file(&new).expect("edited file parses");

			// Non-fn selection rejected.
			let mut a = args("change_signature", "src/widget.rs");
			a.item = Some("Widget".into());
			a.signature = Some("pub fn whatever() {}".into());
			let err = rust_edit_exec(a).unwrap_err().to_string();
			assert!(err.contains("is a struct"), "{err}");
		})
		.await;
	}

	#[tokio::test]
	async fn facade_adds_dedupes_and_skips_existing() {
		let ws = TempWs::new("facade");
		ws.write(
			"src/lib.rs",
			"//! Facade.\nuse std::fmt;\n\npub mod alpha;\n\npub fn vendored() -> u32 {\n\t7\n}\n",
		);
		ws.write("src/none.rs", "pub fn solo() -> u32 {\n\t1\n}\n");
		let original = ws.read("src/lib.rs");

		with_task_workspace(ctx_for(&ws), async {
			let mut a = args("create_facade", "src/lib.rs");
			a.exports = Some(vec![
				"alpha::Widget".into(),
				"alpha::vendored as vendored_fn".into(),
				"alpha::Widget".into(), // duplicate within request
			]);
			let out = rust_edit_exec(a).unwrap();
			assert!(out.contains("added 2 `pub use` re-export(s)"), "{out}");
			assert!(out.contains("1 already present"), "{out}");

			let new = ws.read("src/lib.rs");
			assert_eq!(
				new,
				"//! Facade.\nuse std::fmt;\npub use alpha::Widget;\npub use alpha::vendored as \
				vendored_fn;\n\npub mod alpha;\n\npub fn vendored() -> u32 {\n\t7\n}\n"
			);
			syn::parse_file(&new).expect("edited file parses");

			// Re-running the same exports is a no-op.
			let mut a = args("create_facade", "src/lib.rs");
			a.exports = Some(vec![
				"alpha::Widget".into(),
				"alpha::vendored as vendored_fn".into(),
			]);
			let out = rust_edit_exec(a).unwrap();
			assert!(out.contains("already present; no changes"), "{out}");
			assert_eq!(ws.read("src/lib.rs"), new);

			// No existing use statements: appended at EOF.
			let mut a = args("create_facade", "src/none.rs");
			a.exports = Some(vec!["crate::solo as solo_fn".into()]);
			rust_edit_exec(a).unwrap();
			assert_eq!(
				ws.read("src/none.rs"),
				"pub fn solo() -> u32 {\n\t1\n}\npub use crate::solo as solo_fn;\n"
			);
			assert_eq!(
				original,
				"//! Facade.\nuse std::fmt;\n\npub mod alpha;\n\npub fn vendored() -> u32 {\n\t7\n}\n"
			);
		})
		.await;
	}

	#[tokio::test]
	async fn scope_escape_and_secret_paths_denied() {
		let ws = TempWs::new("scope");
		ws.write("src/allowed/a.rs", FX_MAIN);
		ws.write("src/denied/b.rs", FX_MAIN);
		ws.write(".env.rs", "SECRET = 1\n");
		let canonical = ws.path().canonicalize_plain().expect("canon");
		let scope = TaskScope::try_for_workspace(&canonical, ["src/allowed"], ["src/allowed"])
			.expect("valid scope");
		let ctx = SwarmTaskContext::new_root(1, 4)
			.with_worktree(canonical)
			.with_scope(scope);

		with_task_workspace(ctx, async {
			let mut a = args("replace_item", "src/denied/b.rs");
			a.item = Some("Widget".into());
			a.replacement = Some("pub struct Widget {\n\tpub size: u32,\n}".into());
			let err = rust_edit_exec(a).unwrap_err().to_string();
			assert!(err.contains("scope"), "{err}");

			let mut a = args("replace_item", "../outside.rs");
			a.item = Some("Widget".into());
			a.replacement = Some("pub struct Widget {\n\tpub size: u32,\n}".into());
			let err = rust_edit_exec(a).unwrap_err().to_string().to_lowercase();
			assert!(
				err.contains("outside workspace") || err.contains("escapes"),
				"{err}"
			);

			let mut a = args("replace_item", ".env.rs");
			a.item = Some("Widget".into());
			a.replacement = Some("pub struct Widget {\n\tpub size: u32,\n}".into());
			let err = rust_edit_exec(a).unwrap_err().to_string();
			assert!(err.contains("credential"), "{err}");

			// Scoped write inside the allowed dir still works.
			let mut a = args("replace_item", "src/allowed/a.rs");
			a.item = Some("Widget".into());
			a.replacement = Some("pub struct Widget {\n\tpub size: u32,\n}".into());
			assert!(rust_edit_exec(a).is_ok());
		})
		.await;
	}

	#[tokio::test]
	async fn argument_validation_and_compact_output() {
		let ws = TempWs::new("args");
		ws.write("src/widget.rs", FX_MAIN);

		with_task_workspace(ctx_for(&ws), async {
			let err = rust_edit_exec(args("replace_item", "notes.txt"))
				.unwrap_err()
				.to_string();
			assert!(err.contains("`.rs`"), "{err}");

			let err = rust_edit_exec(args("explode", "src/widget.rs"))
				.unwrap_err()
				.to_string();
			assert!(err.contains("unknown `operation`"), "{err}");

			let err = rust_edit_exec(args("replace_item", "src/widget.rs"))
				.unwrap_err()
				.to_string();
			assert!(err.contains("`item` is required"), "{err}");

			let mut a = args("replace_item", "src/widget.rs");
			a.item = Some("helper".into());
			a.replacement = Some("pub fn helper(_x: u8) -> u32 {\n\t0\n}".into());
			a.compact = Some(true);
			let out = rust_edit_exec(a).unwrap();
			assert!(
				out.starts_with(
					"rust_edit (replace_item): src/widget.rs — replaced fn `helper`"
				),
				"{out}"
			);
			assert!(!out.contains("@@"), "{out}");
			assert!(out.contains("(revision "), "{out}");

			let mut a = args("replace_item", "src/widget.rs");
			a.item = Some("helper".into());
			a.replacement = Some("pub fn helper(x: u8) -> u32 {\n\t0\n}".into());
			a.dry_run = Some(true);
			a.compact = Some(true);
			let out = rust_edit_exec(a).unwrap();
			assert!(out.contains("no files written"), "{out}");
		})
		.await;
	}
}
