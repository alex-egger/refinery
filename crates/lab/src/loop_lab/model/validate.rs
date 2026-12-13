//! Bounded field validators shared by the Loop Lab schema types.

use serde_json::json;

use refinery_swarm::change_spec::{CHANGE_SPEC_SCHEMA_VERSION, ChangeSpec};

use super::{MAX_ARTIFACT_PATH_CHARS, MAX_CASES, MAX_RAW_INPUT_BYTES};
use refinery_base::Error;
use refinery_base::error::Context as _;

pub(super) fn ensure_bounded_raw(raw: &str) -> Result<(), Error> {
	if raw.len() > MAX_RAW_INPUT_BYTES {
		return Err(
			format!("input document exceeds the {MAX_RAW_INPUT_BYTES}-byte limit").into(),
		);
	}
	Ok(())
}

fn validate_text(
	field: &str,
	value: &str,
	max_chars: usize,
	allow_newlines: bool,
	allow_empty: bool,
) -> Result<(), Error> {
	if value.is_empty() {
		return if allow_empty {
			Ok(())
		} else {
			Err(format!("{field} must not be empty").into())
		};
	}
	if value.chars().count() > max_chars {
		return Err(format!("{field} exceeds the {max_chars}-character limit").into());
	}
	for ch in value.chars() {
		if ch == '\0' {
			return Err(format!("{field} contains a forbidden NUL character").into());
		}
		if !allow_newlines && (ch == '\n' || ch == '\r') {
			return Err(format!("{field} must be a single line").into());
		}
		if ch.is_control() && ch != '\n' && ch != '\r' && ch != '\t' {
			return Err(format!("{field} contains a forbidden control character").into());
		}
	}
	Ok(())
}

pub(super) fn validate_nonempty(
	field: &str,
	value: &str,
	max_chars: usize,
	multiline: bool,
) -> Result<(), Error> {
	validate_text(field, value, max_chars, multiline, false)
}

pub(super) fn validate_optional_text(
	field: &str,
	value: &str,
	max_chars: usize,
	multiline: bool,
) -> Result<(), Error> {
	validate_text(field, value, max_chars, multiline, true)
}

/// Clamp `value` to what [`validate_text`] accepts for a bounded field: characters the field
/// may not hold are replaced, and anything past `max_chars` is cut with a marker that says so.
///
/// Bounded evidence is truncated, never fatal. A trial that produced a long error, a long
/// status or a long path list still records what it saw; losing the whole run to one long
/// string would throw away every other trial's evidence with it.
pub(crate) fn bounded_text(value: &str, max_chars: usize, multiline: bool) -> String {
	const MARKER: &str = " …[truncated]";
	let mut out = String::with_capacity(value.len().min(max_chars));
	for ch in value.chars() {
		let safe = match ch {
			'\0' => '\u{FFFD}',
			'\n' | '\r' if !multiline => ' ',
			c if c.is_control() && !matches!(c, '\n' | '\r' | '\t') => '\u{FFFD}',
			c => c,
		};
		out.push(safe);
	}
	if out.chars().count() <= max_chars {
		return out;
	}
	let marker_chars = MARKER.chars().count();
	if max_chars <= marker_chars {
		return out.chars().take(max_chars).collect();
	}
	let mut cut: String = out.chars().take(max_chars - marker_chars).collect();
	cut.push_str(MARKER);
	cut
}

pub(super) fn validate_artifact_path(
	field: &str,
	value: &str,
	allow_empty: bool,
) -> Result<(), Error> {
	validate_text(field, value, MAX_ARTIFACT_PATH_CHARS, false, allow_empty)
}

/// Case IDs, model names and baseline names that are safe to pass as CLI arguments or
/// filenames.
pub(crate) fn validate_safe_token(
	field: &str,
	value: &str,
	max_chars: usize,
) -> Result<(), Error> {
	validate_nonempty(field, value, max_chars, false)?;
	let Some(first) = value.chars().next() else {
		return Err(format!("{field} must not be empty").into());
	};
	if !first.is_ascii_alphanumeric() && first != '_' {
		return Err(format!("{field} must start with an ASCII letter, digit, or `_`").into());
	}
	if !value
		.chars()
		.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
	{
		return Err(
			format!("{field} may contain only ASCII letters, digits, `_`, and `-`").into(),
		);
	}
	Ok(())
}

pub(super) fn validate_cost(field: &str, value: f64, allow_zero: bool) -> Result<(), Error> {
	if !value.is_finite() {
		return Err(format!("{field} must be finite").into());
	}
	if value < 0.0 || (!allow_zero && value == 0.0) {
		return Err(format!(
			"{field} must be {}",
			if allow_zero {
				"nonnegative"
			} else {
				"positive"
			}
		)
		.into());
	}
	Ok(())
}

/// Reuse the ProofPatch scope validator instead of duplicating its path rules. A minimal
/// `ChangeSpec` parsed through serde supplies the required dummy title/goal; only the normalized
/// `allowed_paths` are retained here. This keeps Loop Lab scope semantics in lockstep with the
/// paths the runtime actually enforces.
pub(super) fn normalize_allowed_paths(paths: &[String]) -> Result<Vec<String>, Error> {
	if paths.is_empty() || paths.len() > MAX_CASES {
		return Err(
			format!("allowed_paths must contain between 1 and {MAX_CASES} paths").into(),
		);
	}
	// ProofPatch's own version, not Loop Lab's: this is a `ChangeSpec` being parsed, and the
	// two schemas move independently.
	let input = json!({
		"schema_version": CHANGE_SPEC_SCHEMA_VERSION,
		"title": "loop lab allowed paths",
		"goal": "validate workspace-relative scope",
		"allowed_paths": paths,
	});
	let mut spec: ChangeSpec =
		serde_json::from_value(input).context("allowed_paths: invalid scope input")?;
	spec.validate().context("allowed_paths")?;
	Ok(spec.allowed_paths)
}

// ---------------------------------------------------------------------------
// Input contracts
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
	use super::super::{MAX_LOG_CHARS, MAX_TEXT_CHARS};

	use super::*;

	#[test]
	fn bounded_text_cuts_what_a_field_may_not_hold() {
		let long = "x".repeat(1_000);
		let bounded = bounded_text(&long, MAX_TEXT_CHARS, false);
		assert!(bounded.chars().count() <= MAX_TEXT_CHARS);
		assert!(bounded.ends_with("[truncated]"));
		assert!(validate_nonempty("reason", &bounded, MAX_TEXT_CHARS, false).is_ok());
	}

	#[test]
	fn bounded_text_flattens_what_a_single_line_field_may_not_hold() {
		let raw = "line one\nline two\r\u{0}bell\u{7}";
		let bounded = bounded_text(raw, MAX_TEXT_CHARS, false);
		assert!(!bounded.contains('\n') && !bounded.contains('\r'));
		assert!(validate_nonempty("reason", &bounded, MAX_TEXT_CHARS, false).is_ok());
	}

	#[test]
	fn bounded_text_keeps_newlines_in_a_multiline_field() {
		assert_eq!(bounded_text("one\ntwo", MAX_LOG_CHARS, true), "one\ntwo");
	}

	#[test]
	fn bounded_text_leaves_a_short_value_alone() {
		assert_eq!(bounded_text("short", MAX_TEXT_CHARS, false), "short");
	}
}
