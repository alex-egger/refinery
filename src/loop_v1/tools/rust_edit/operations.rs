//! The five `rust_edit` operations: each locates its target and plans one `AppliedEdit`
//! byte-range splice of the workspace file.

use rig::tool::ToolExecutionError;
use syn::Item;

use super::{AppliedEdit, RustEditArgs};
use super::lex::{Lex, scan_items};
use super::locate::{ItemSel, inherent_impls_for, locate_fn, locate_item, parse_item_span};
use super::text::{line_indent, line_span_desc, reindent};
use super::validate::{
	is_rust_ident, normalize_export_spec, parse_signature_header, parse_visibility_spec,
	required_arg, use_statement_body,
};

// ── operations ───────────────────────────────────────────────────────────────

/// `replace_item`: replace exactly the source span of the uniquely located item.
pub(super) fn op_replace_item(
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
pub(super) fn op_insert_impl_method(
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
pub(super) fn op_update_visibility(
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
pub(super) fn op_change_signature(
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
pub(super) fn op_create_facade(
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
