//! Applying the edits to a file's lines, and the post-edit preview.

use core::result::Result;

use rig::tool::ToolExecutionError;

use super::edit::LineEdit;
use crate::workspace::{format_numbered_range, split_file_lines};

mod resolve;

use resolve::{ResolvedEdit, resolve_edit};

// Post-edit previews intentionally show only the changed lines (with fresh `LINE#HASH`
// anchors), not surrounding context, to keep model I/O compact.

pub struct PatchOutcome {
	pub new_content: String,
	pub applied: usize,
	pub total_lines: usize,
	pub preview: String,
}

/// Every edit resolved against the file and applied in one pass, or the sentence that says which
/// edit could not be and why.
pub fn apply_edits_to_text(
	raw: &str,
	edits: &[LineEdit],
	file_label: &str,
) -> Result<PatchOutcome, ToolExecutionError> {
	if edits.is_empty() {
		return Err(ToolExecutionError::other("`edits` must not be empty"));
	}

	let split = split_file_lines(raw);
	let was_empty = split.lines.is_empty();
	let mut lines: Vec<String> = split.lines.into_iter().map(str::to_owned).collect();

	let mut resolved_edits = Vec::with_capacity(edits.len());
	for edit in edits {
		resolved_edits.push(resolve_edit(edit, &lines)?);
	}
	resolved_edits.sort_by_key(|edit| (edit.lo, edit.hi));
	check_no_overlaps(&resolved_edits, file_label)?;

	let post_spans = post_edit_spans(&resolved_edits);
	let applied = resolved_edits.len();
	splice_all(&mut lines, resolved_edits);

	let preview = build_post_edit_preview(&lines, &post_spans);
	let new_content = join_lines(&lines, split.newline, split.trailing_newline, was_empty);

	Ok(PatchOutcome {
		new_content,
		applied,
		total_lines: lines.len(),
		preview,
	})
}

/// Two edits that touch the same lines are refused before either of them is applied.
fn check_no_overlaps(
	resolved: &[ResolvedEdit],
	file_label: &str,
) -> Result<(), ToolExecutionError> {
	for pair in resolved.windows(2) {
		let a = &pair[0];
		let b = &pair[1];
		if a.hi > b.lo || (a.lo == b.lo && a.hi == b.hi) {
			return Err(ToolExecutionError::other(format!(
				"overlapping edits in `{file_label}` around lines {}..={}; combine or separate ranges",
				a.lo + 1,
				b.hi.max(1)
			)));
		}
	}
	Ok(())
}

/// Where each edit's new lines land, once every earlier edit has shifted the file.
fn post_edit_spans(resolved: &[ResolvedEdit]) -> Vec<(usize, usize)> {
	let mut spans = Vec::with_capacity(resolved.len());
	let mut delta: isize = 0;
	for edit in resolved {
		let new_lo = (edit.lo as isize + delta) as usize;
		let new_hi = new_lo + edit.new_lines.len();
		spans.push((new_lo, new_hi));
		delta += edit.new_lines.len() as isize - (edit.hi - edit.lo) as isize;
	}
	spans
}

/// Every edit spliced in, last first, so an earlier edit's lines are still where it found them.
fn splice_all(lines: &mut Vec<String>, resolved: Vec<ResolvedEdit>) {
	for edit in resolved.into_iter().rev() {
		lines.splice(edit.lo..edit.hi, edit.new_lines);
	}
}

/// The lines back into one string, in the newline the file used, with the one it ended with.
fn join_lines(
	lines: &[String],
	newline: &str,
	trailing_newline: bool,
	was_empty: bool,
) -> String {
	if lines.is_empty() {
		return String::new();
	}
	let mut joined = lines.join(newline);
	if trailing_newline || was_empty {
		joined.push_str(newline);
	}
	joined
}

pub fn build_post_edit_preview(lines: &[String], post_spans: &[(usize, usize)]) -> String {
	if lines.is_empty() {
		return "(file is now empty)".to_string();
	}

	let total = lines.len();
	let mut spans: Vec<(usize, usize)> = Vec::with_capacity(post_spans.len());
	for &(new_lo, new_hi) in post_spans {
		let first = new_lo + 1; // 0-based insertion point -> 1-based line
		if new_hi > new_lo {
			// Changed lines only: the freshly written range, with fresh hash anchors.
			spans.push((first, new_hi.min(total)));
		} else if first <= total {
			// Deletion: anchor the single line that shifted into the edit point.
			spans.push((first, first));
		}
	}
	spans.sort_unstable();

	let mut merged: Vec<(usize, usize)> = Vec::new();
	for (lo, hi) in spans {
		if let Some(prev) = merged.last_mut()
			&& lo <= prev.1 + 1
		{
			prev.1 = prev.1.max(hi);
		} else {
			merged.push((lo, hi));
		}
	}

	if merged.is_empty() {
		return "(no lines at edit anchors)".to_string();
	}
	merged
		.into_iter()
		.map(|(lo, hi)| format_numbered_range(lines, lo, hi))
		.filter(|block| !block.is_empty())
		.collect::<Vec<_>>()
		.join("\n...\n")
}
