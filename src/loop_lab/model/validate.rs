//! Bounded field validators shared by the Loop Lab schema types.

use serde_json::json;

use crate::proofpatch::{CHANGE_SPEC_SCHEMA_VERSION, ChangeSpec};

use super::{MAX_ARTIFACT_PATH_CHARS, MAX_CASES, MAX_RAW_INPUT_BYTES};

pub(super) fn ensure_bounded_raw(raw: &str) -> Result<(), String> {
	if raw.len() > MAX_RAW_INPUT_BYTES {
		return Err(format!(
			"input document exceeds the {MAX_RAW_INPUT_BYTES}-byte limit"
		));
	}
	Ok(())
}

fn validate_text(
	field: &str,
	value: &str,
	max_chars: usize,
	allow_newlines: bool,
	allow_empty: bool,
) -> Result<(), String> {
	if value.is_empty() {
		return if allow_empty {
			Ok(())
		} else {
			Err(format!("{field} must not be empty"))
		};
	}
	if value.chars().count() > max_chars {
		return Err(format!("{field} exceeds the {max_chars}-character limit"));
	}
	for ch in value.chars() {
		if ch == '\0' {
			return Err(format!("{field} contains a forbidden NUL character"));
		}
		if !allow_newlines && (ch == '\n' || ch == '\r') {
			return Err(format!("{field} must be a single line"));
		}
		if ch.is_control() && ch != '\n' && ch != '\r' && ch != '\t' {
			return Err(format!("{field} contains a forbidden control character"));
		}
	}
	Ok(())
}

pub(super) fn validate_nonempty(
	field: &str,
	value: &str,
	max_chars: usize,
	multiline: bool,
) -> Result<(), String> {
	validate_text(field, value, max_chars, multiline, false)
}

pub(super) fn validate_optional_text(
	field: &str,
	value: &str,
	max_chars: usize,
	multiline: bool,
) -> Result<(), String> {
	validate_text(field, value, max_chars, multiline, true)
}

pub(super) fn validate_artifact_path(
	field: &str,
	value: &str,
	allow_empty: bool,
) -> Result<(), String> {
	validate_text(field, value, MAX_ARTIFACT_PATH_CHARS, false, allow_empty)
}

/// Case IDs, model names and baseline names that are safe to pass as CLI arguments or
/// filenames.
pub(crate) fn validate_safe_token(
	field: &str,
	value: &str,
	max_chars: usize,
) -> Result<(), String> {
	validate_nonempty(field, value, max_chars, false)?;
	let Some(first) = value.chars().next() else {
		return Err(format!("{field} must not be empty"));
	};
	if !first.is_ascii_alphanumeric() && first != '_' {
		return Err(format!(
			"{field} must start with an ASCII letter, digit, or `_`"
		));
	}
	if !value
		.chars()
		.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
	{
		return Err(format!(
			"{field} may contain only ASCII letters, digits, `_`, and `-`"
		));
	}
	Ok(())
}

pub(super) fn validate_cost(field: &str, value: f64, allow_zero: bool) -> Result<(), String> {
	if !value.is_finite() {
		return Err(format!("{field} must be finite"));
	}
	if value < 0.0 || (!allow_zero && value == 0.0) {
		return Err(format!(
			"{field} must be {}",
			if allow_zero {
				"nonnegative"
			} else {
				"positive"
			}
		));
	}
	Ok(())
}

/// Reuse the ProofPatch scope validator instead of duplicating its path rules. A minimal
/// `ChangeSpec` parsed through serde supplies the required dummy title/goal; only the normalized
/// `allowed_paths` are retained here. This keeps Loop Lab scope semantics in lockstep with the
/// paths the runtime actually enforces.
pub(super) fn normalize_allowed_paths(paths: &[String]) -> Result<Vec<String>, String> {
	if paths.is_empty() || paths.len() > MAX_CASES {
		return Err(format!(
			"allowed_paths must contain between 1 and {MAX_CASES} paths"
		));
	}
	// ProofPatch's own version, not Loop Lab's: this is a `ChangeSpec` being parsed, and the
	// two schemas move independently.
	let input = json!({
		"schema_version": CHANGE_SPEC_SCHEMA_VERSION,
		"title": "loop lab allowed paths",
		"goal": "validate workspace-relative scope",
		"allowed_paths": paths,
	});
	let mut spec: ChangeSpec = serde_json::from_value(input)
		.map_err(|error| format!("allowed_paths: invalid scope input: {error}"))?;
	spec.validate()
		.map_err(|error| format!("allowed_paths: {error}"))?;
	Ok(spec.allowed_paths)
}

// ---------------------------------------------------------------------------
// Input contracts
// ---------------------------------------------------------------------------
