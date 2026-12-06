//! Argument validation and small spec parsers for the `rust_edit` operations: required
//! fields, identifiers, signatures, visibility specs, and facade re-export specs.

use rig::tool::ToolExecutionError;
use syn::Visibility;

use crate::loop_v1::tools::outline::is_ident_byte;

use super::lex::{Lex, scan_items};

// ── signature parsing ─────────────────────────────────────────────────────────

/// Extract the verbatim replacement header from a `signature` argument. Accepts either
/// a bare signature (optionally with a leading visibility) or a complete function
/// item (whose body is discarded; only the header is spliced).
pub(super) fn parse_signature_header(raw: &str) -> Result<String, ToolExecutionError> {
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
pub(super) fn normalize_export_spec(spec: &str) -> Result<String, ToolExecutionError> {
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
pub(super) fn use_statement_body(item_text: &str) -> Option<String> {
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
pub(super) fn parse_visibility_spec(raw: &str) -> Result<(String, bool), ToolExecutionError> {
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

pub(super) fn required_arg(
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
pub(super) fn is_rust_ident(s: &str) -> bool {
	let b = s.as_bytes();
	if b.is_empty() || (!b[0].is_ascii_alphabetic() && b[0] != b'_') {
		return false;
	}
	b[1..].iter().all(|&c| is_ident_byte(c))
}
