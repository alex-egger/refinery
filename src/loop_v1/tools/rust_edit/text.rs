//! Text helpers for `rust_edit`: indentation, line math, content revisions, anchors,
//! diff clipping, and the outcome report renderer.

use crate::loop_v1::tools::workspace::{line_hash, split_file_lines};

use super::{Operation, MAX_DIFF_CHARS};

// ── text helpers ─────────────────────────────────────────────────────────────

/// Re-emit `raw` at `indent`: strip the common leading whitespace of its lines and
/// prefix every non-empty line with `indent`, preserving internal line structure.
pub(super) fn reindent(raw: &str, indent: &str) -> String {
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
pub(super) fn line_indent(text: &str, byte: usize) -> Option<String> {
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
pub(super) fn line_span_desc(text: &str, start: usize, end: usize) -> String {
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
pub(super) fn content_revision(content: &str) -> String {
	format!("{:08x}", fnv1a64(content.as_bytes()))
}

/// `LINE#HASH|text` anchor for the line containing `byte`.
pub(super) fn anchor_of(text: &str, byte: usize) -> Option<String> {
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
pub(super) fn render_outcome(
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
