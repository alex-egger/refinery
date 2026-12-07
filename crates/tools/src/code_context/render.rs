//! Rendering and budget enforcement: UTF-8-safe line clipping and deterministic plan
//! slices under the token budget.

use super::plan::Plan;
use super::query::{NormalizedQuery, encode_cursor};

/// Approximate bytes (and chars) accounted per token for the hard output caps.
const CHARS_PER_TOKEN: usize = 4;
/// Byte/char/token headroom reserved for the footer (omitted summary + `continue:` cursor).
const FOOTER_RESERVE_BYTES: usize = 320;
const FOOTER_RESERVE_CHARS: usize = 320;
const FOOTER_RESERVE_TOKENS: usize = 80;
/// Maximum rendered characters per output line before UTF-8-safe clipping.
const MAX_LINE_CHARS: usize = 150;

// ── UTF-8-safe clipping (shared hash helpers live in `workspace`) ──────────

/// Clip `text` to at most `MAX_LINE_CHARS` characters (never splitting a UTF-8 code point),
/// appending an explicit omitted-count marker.
pub(super) fn clip_line(text: &str) -> String {
	let n = text.chars().count();
	if n <= MAX_LINE_CHARS {
		return text.to_string();
	}
	let prefix: String = text.chars().take(MAX_LINE_CHARS).collect();
	format!("{prefix}… +{} chars", n - MAX_LINE_CHARS)
}

/// Clip `text` to at most `max` characters (UTF-8-safe), appending an ellipsis when truncated.
pub(super) fn clip_chars(text: &str, max: usize) -> String {
	let n = text.chars().count();
	if n <= max {
		return text.to_string();
	}
	let mut out: String = text.chars().take(max).collect();
	out.push('…');
	out
}

/// Byte-bounded UTF-8-safe truncation used only by the defensive forward-progress path.
fn truncate_utf8_bytes(text: &str, max_bytes: usize) -> String {
	if text.len() <= max_bytes {
		return text.to_string();
	}
	let mut end = max_bytes;
	while end > 0 && !text.is_char_boundary(end) {
		end -= 1;
	}
	let mut out = text[..end].to_string();
	out.push('…');
	out
}

// ── Rendering & budget enforcement ────────────────────────────────────────────

/// Render the plan slice starting at `start`, enforcing byte/char/approx-token caps with a
/// reserved footer, and emit either a `continue:` cursor or an end-of-results marker.
pub(super) fn render_slice(
	plan: &Plan,
	q: &NormalizedQuery,
	start: usize,
	continued: bool,
) -> String {
	let budget = q.token_budget;
	let hard_cap = budget.saturating_mul(CHARS_PER_TOKEN);
	let byte_cap = hard_cap.saturating_sub(FOOTER_RESERVE_BYTES);
	let char_cap = hard_cap.saturating_sub(FOOTER_RESERVE_CHARS);
	let token_cap = budget.saturating_sub(FOOTER_RESERVE_TOKENS);

	let mut bytes = 0usize;
	let mut chars = 0usize;
	let mut tokens = 0usize;
	let mut idx = start;
	let mut forced: Option<String> = None;

	while idx < plan.lines.len() {
		let line = plan.lines[idx].as_str();
		let lb = line.len();
		let lc = line.chars().count();
		let lt = lc.div_ceil(4);
		if bytes + lb + 1 > byte_cap || chars + lc + 1 > char_cap || tokens + lt > token_cap {
			if idx == start {
				// Defensive forward-progress guarantee (unreachable given MAX_LINE_CHARS and
				// the minimum 256-token budget): emit a byte-safe truncated prefix and skip on.
				let fl = truncate_utf8_bytes(line, byte_cap.saturating_sub(bytes + 1));
				bytes += fl.len() + 1;
				tokens += fl.chars().count().div_ceil(4);
				forced = Some(fl);
				idx += 1;
			}
			break;
		}
		bytes += lb + 1;
		chars += lc + 1;
		tokens += lt;
		idx += 1;
	}

	let mut out = String::new();
	if let Some(f) = &forced {
		out.push_str(f);
		out.push('\n');
	} else {
		for l in &plan.lines[start..idx] {
			out.push_str(l);
			out.push('\n');
		}
	}

	if continued {
		out.push_str(&format!(
			"code_context qfp={:08x} (slice from offset {start})\n",
			q.fingerprint
		));
	}
	if idx < plan.lines.len() {
		let parts: Vec<String> = plan
			.sections
			.iter()
			.filter_map(|s| {
				if idx < s.end {
					Some(format!("{} {}", s.name, s.end - idx.max(s.start)))
				} else {
					None
				}
			})
			.collect();
		let omitted = if parts.is_empty() {
			format!("{} further line(s)", plan.lines.len() - idx)
		} else {
			parts.join(", ")
		};
		out.push_str(&format!(
			"omitted: {omitted} (≈{tokens}/{budget} tokens used)\n"
		));
		out.push_str(&format!(
			"continue: {} (re-send the identical query args with `continuation` set to this \
cursor)\n",
			encode_cursor(q.fingerprint, plan.plan_fp, idx)
		));
	} else {
		out.push_str(&format!(
			"[end of results: ≈{tokens}/{budget} tokens, {bytes} bytes]\n"
		));
	}
	if out.ends_with('\n') {
		out.pop();
	}

	debug_assert!(out.len() <= hard_cap, "byte cap violated");
	debug_assert!(out.chars().count() <= hard_cap, "char cap violated");
	out
}
