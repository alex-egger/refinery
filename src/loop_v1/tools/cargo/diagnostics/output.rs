//! Verify badges, bounded diagnostic output, middle truncation, overflow log pointers, and
//! the composed check output.

use std::{
	env, fs,
	path::Path,
	sync::atomic::{AtomicU64, Ordering},
};

use crate::loop_v1::paths::CanonicalizeExt;
use crate::loop_v1::tools::workspace::{
	active_verify_tracker, display_relative, effective_cargo_target_dir,
};

use super::parse::ParsedCheckReport;

pub(super) const MAX_CHECK_DIAGNOSTICS: usize = 15;
pub(super) const MAX_DIAG_OUTPUT_CHARS: usize = 8_000;
pub const MAX_TEST_OUTPUT_CHARS: usize = 6_000;
const OVERFLOW_RING_SLOTS: u64 = 8;
const MAX_OVERFLOW_LOG_BYTES: usize = 4 * 1024 * 1024;
static OVERFLOW_LOG_SEQ: AtomicU64 = AtomicU64::new(0);

pub fn verify_badge() -> &'static str {
	if active_verify_tracker().needs_verification() {
		"[verify: tests still pending — run `cargo_test` or `cargo_verify`]"
	} else {
		"[workspace verified ✓]"
	}
}

pub fn targeted_verify_badge() -> &'static str {
	if active_verify_tracker().needs_verification() {
		"[targeted verify ✓ — full workspace verification still pending; run unfiltered `cargo_verify`]"
	} else {
		"[targeted verify ✓ — filtered subset only; run unfiltered `cargo_verify` for full verification]"
	}
}

pub fn failed_verify_badge() -> &'static str {
	"[verify: failed — fix errors and re-run `cargo_verify`]"
}

pub fn truncate_middle_tracked(text: &str, max_chars: usize) -> (String, bool) {
	let char_count = text.chars().count();
	if char_count <= max_chars {
		return (text.to_string(), false);
	}
	let half = max_chars / 2;
	let head_end = text
		.char_indices()
		.nth(half)
		.map(|(i, _)| i)
		.unwrap_or(text.len());
	let tail_start = text
		.char_indices()
		.nth(char_count.saturating_sub(half))
		.map(|(i, _)| i)
		.unwrap_or(0);
	let omitted = char_count.saturating_sub(half * 2);
	(
		format!(
			"{}\n... [{omitted} chars omitted] ...\n{}",
			&text[..head_end],
			&text[tail_start..]
		),
		true,
	)
}

#[cfg(test)]
pub fn truncate_middle(text: &str, max_chars: usize) -> String {
	truncate_middle_tracked(text, max_chars).0
}

/// Append bounded diagnostic groups (capped by `MAX_CHECK_DIAGNOSTICS` and `MAX_DIAG_OUTPUT_CHARS`).
/// Returns `true` if any diagnostic groups or characters were truncated.
pub fn append_bounded_diagnostics_tracked(out: &mut String, entries: &[String]) -> bool {
	if entries.is_empty() {
		return false;
	}
	out.push('\n');
	let max_groups = entries.len().min(MAX_CHECK_DIAGNOSTICS);
	let mut used_chars = 0usize;
	let mut included = 0usize;
	let mut char_truncated = false;

	for entry in &entries[..max_groups] {
		let entry_chars = entry.chars().count();
		if included == 0 && entry_chars > MAX_DIAG_OUTPUT_CHARS {
			let (trunc, _) = truncate_middle_tracked(entry, MAX_DIAG_OUTPUT_CHARS);
			out.push_str(&trunc);
			included = 1;
			char_truncated = true;
			break;
		}
		let sep_chars = if included == 0 { 0 } else { 2 };
		if included > 0 && used_chars + sep_chars + entry_chars > MAX_DIAG_OUTPUT_CHARS {
			char_truncated = true;
			break;
		}
		if included > 0 {
			out.push_str("\n\n");
		}
		out.push_str(entry);
		used_chars += sep_chars + entry_chars;
		included += 1;
	}

	let omitted = entries.len().saturating_sub(included);
	if omitted > 0 {
		out.push_str(&format!("\n... (+{omitted} more diagnostics omitted)"));
		return true;
	}
	char_truncated
}

/// Persist complete untruncated output into a bounded ring-buffer directory (`slot % 8`) and
/// return a workspace-relative (if inside `workspace_root()`) or absolute display path.
pub(super) fn persist_overflow_output_in(
	log_dir: &Path,
	kind: &str,
	full_output: &str,
) -> Option<String> {
	if full_output.trim().is_empty() {
		return None;
	}
	fs::create_dir_all(log_dir).ok()?;
	let slot = OVERFLOW_LOG_SEQ.fetch_add(1, Ordering::Relaxed) % OVERFLOW_RING_SLOTS;
	let safe_kind: String = kind
		.chars()
		.map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
		.collect();
	let path = log_dir.join(format!("cargo-{safe_kind}-{slot}.log"));
	let bytes = full_output.as_bytes();
	let slice = if bytes.len() > MAX_OVERFLOW_LOG_BYTES {
		&bytes[..MAX_OVERFLOW_LOG_BYTES]
	} else {
		bytes
	};
	fs::write(&path, slice).ok()?;
	let canon = path.canonicalize_plain().unwrap_or(path);
	Some(display_relative(&canon))
}

pub fn persist_overflow_output(kind: &str, full_output: &str) -> Option<String> {
	let primary_dir = effective_cargo_target_dir().join("loop-diagnostics");
	if let Some(saved) = persist_overflow_output_in(&primary_dir, kind, full_output) {
		return Some(saved);
	}
	let fallback_dir =
		env::temp_dir().join(format!("loop-cargo-diagnostics-{}", std::process::id()));
	persist_overflow_output_in(&fallback_dir, kind, full_output)
}

pub fn append_overflow_pointer(out: &mut String, log_path: Option<&str>) {
	if let Some(path) = log_path.map(str::trim).filter(|s| !s.is_empty()) {
		out.push_str(&format!("\n[complete output saved to: {path}]"));
	}
}

pub fn format_check_output_with_overflow(
	label: &str,
	ok: bool,
	report: &ParsedCheckReport,
	stderr: &str,
	full_raw_output: Option<&str>,
) -> String {
	let status = if ok { "ok" } else { "failed" };
	let err_noun = if report.errors == 1 {
		"error"
	} else {
		"errors"
	};
	let warn_noun = if report.warnings == 1 {
		"warning"
	} else {
		"warnings"
	};
	let badge = if ok {
		verify_badge()
	} else {
		failed_verify_badge()
	};

	let mut out = format!(
		"{label}: {status} ({} {err_noun}, {} {warn_noun}) {badge}",
		report.errors, report.warnings,
	);

	let mut truncated = report.omitted_samples > 0;
	if !report.entries.is_empty() {
		if append_bounded_diagnostics_tracked(&mut out, &report.entries) {
			truncated = true;
		}
	} else if !ok && !stderr.is_empty() {
		out.push_str("\n--- stderr ---\n");
		let (trunc_stderr, was_trunc) = truncate_middle_tracked(stderr, MAX_TEST_OUTPUT_CHARS);
		out.push_str(&trunc_stderr);
		truncated |= was_trunc;
	}

	if truncated && let Some(raw) = full_raw_output {
		let log_path = persist_overflow_output("check", raw);
		append_overflow_pointer(&mut out, log_path.as_deref());
	}

	out
}

#[cfg(test)]
pub fn format_check_output(
	label: &str,
	ok: bool,
	report: &ParsedCheckReport,
	stderr: &str,
) -> String {
	format_check_output_with_overflow(label, ok, report, stderr, None)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn caps_diagnostic_entries_chars_and_writes_overflow_log_pointer() {
		let entries: Vec<String> = (1..=20).map(|i| format!("diag {i}")).collect();
		let mut out = String::from("header");
		assert!(append_bounded_diagnostics_tracked(&mut out, &entries));
		assert!(out.contains("diag 15"));
		assert!(!out.contains("diag 16"));
		assert!(out.contains("(+5 more diagnostics omitted)"));

		// Char budget cap even when group count <= MAX_CHECK_DIAGNOSTICS
		let huge_entries: Vec<String> = (1..=5)
			.map(|i| format!("group-{i}: {}", "x".repeat(3_000)))
			.collect();
		let mut char_capped = String::from("header");
		assert!(append_bounded_diagnostics_tracked(
			&mut char_capped,
			&huge_entries
		));
		assert!(char_capped.contains("group-1:"));
		assert!(char_capped.contains("group-2:"));
		assert!(!char_capped.contains("group-5:"));
		assert!(char_capped.contains("more diagnostics omitted"));

		// Overflow log ring buffer writes complete output and returns path
		let tmp = env::temp_dir().join(format!(
			"loop_diag_overflow_{}_{}",
			std::process::id(),
			OVERFLOW_LOG_SEQ.fetch_add(1, Ordering::Relaxed)
		));
		let saved = persist_overflow_output_in(&tmp, "test", "complete raw stream\n").unwrap();
		assert!(saved.contains("cargo-test-"));
		let mut with_ptr = String::from("truncated body");
		append_overflow_pointer(&mut with_ptr, Some(&saved));
		assert!(with_ptr.contains("[complete output saved to:"));

		let long = "a".repeat(200);
		let trunc = truncate_middle(&long, 40);
		assert!(trunc.contains("[160 chars omitted]"));

		let _ = fs::remove_dir_all(&tmp);
	}
}
