//! Applying the edits to a file's lines, and the post-edit preview.

use core::result::Result;

use rig::tool::ToolExecutionError;

use super::edit::{EditOp, LineEdit};
use crate::loop_v1::tools::workspace::{LineAnchor, format_numbered_range, split_file_lines};

// Post-edit previews intentionally show only the changed lines (with fresh `LINE#HASH`
// anchors), not surrounding context, to keep model I/O compact.

pub(crate) struct PatchOutcome {
	pub new_content: String,
	pub applied: usize,
	pub total_lines: usize,
	pub preview: String,
}

pub(crate) fn apply_edits_to_text(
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

	struct ResolvedEdit {
		lo: usize,
		hi: usize,
		new_lines: Vec<String>,
	}

	let mut resolved_edits = Vec::with_capacity(edits.len());

	for edit in edits {
		let require_start = || -> Result<LineAnchor, ToolExecutionError> {
			edit.start.ok_or_else(|| {
				ToolExecutionError::other("`start` anchor is required for this edit operation")
			})
		};

		let split_replacement = |text: &str| -> Vec<String> {
			text.split('\n')
				.map(|s| s.strip_suffix('\r').unwrap_or(s).to_string())
				.collect()
		};

		let resolved = match edit.op {
			EditOp::Append => {
				if let Some(anchor) = edit.start
					&& anchor != LineAnchor::Eof
				{
					return Err(ToolExecutionError::other(
						"when `op` is 'append', omit `start` or set it to 'EOF'",
					));
				}
				if edit.end.is_some() {
					return Err(ToolExecutionError::other(
						"`end` must be omitted when `op` is 'append'",
					));
				}
				let text = edit
					.replacement
					.as_deref()
					.or(edit.replace.as_deref())
					.ok_or_else(|| {
						ToolExecutionError::other("'append' requires `replacement` text")
					})?;
				ResolvedEdit {
					lo: lines.len(),
					hi: lines.len(),
					new_lines: split_replacement(text),
				}
			}
			EditOp::Sub => {
				let s_line = require_start()?.resolve_line(&lines)?;
				let e_line = match edit.end {
					Some(e) => e.resolve_line(&lines)?,
					None => s_line,
				};
				if e_line < s_line {
					return Err(ToolExecutionError::other(format!(
						"edit `end` line ({e_line}) is before `start` line ({s_line})"
					)));
				}
				let needle_raw = edit.find.as_deref().ok_or_else(|| {
					ToolExecutionError::other("`op: 'sub'` requires `find` text")
				})?;
				let needle = needle_raw.replace("\r\n", "\n");
				if needle.is_empty() {
					return Err(ToolExecutionError::other(
						"`find` in `op: 'sub'` must not be empty",
					));
				}
				let rep_raw = edit
					.replace
					.as_deref()
					.or(edit.replacement.as_deref())
					.ok_or_else(|| {
						ToolExecutionError::other(
							"`op: 'sub'` requires `replace` text (use \"\" to delete substring)",
						)
					})?;
				let rep = rep_raw.replace("\r\n", "\n");

				let region = lines[s_line - 1..e_line].join("\n");
				let count = region.matches(&needle).count();
				if count == 0 {
					return Err(ToolExecutionError::other(format!(
						"`find` text {:?} not found in lines {s_line}..={e_line}:\n{}",
						needle,
						format_numbered_range(&lines, s_line, e_line)
					)));
				}
				if count > 1 && !edit.all {
					return Err(ToolExecutionError::other(format!(
						"`find` text {:?} matched {count} times in lines {s_line}..={e_line}; pass `all: true` to replace all occurrences or narrow `start`..`end`",
						needle
					)));
				}

				let updated = if edit.all {
					region.replace(&needle, &rep)
				} else {
					region.replacen(&needle, &rep, 1)
				};

				let new_lines = if updated.is_empty() && rep.is_empty() && region == needle {
					vec![String::new()]
				} else {
					split_replacement(&updated)
				};

				ResolvedEdit {
					lo: s_line - 1,
					hi: e_line,
					new_lines,
				}
			}
			EditOp::InsertBefore => {
				if edit.end.is_some() {
					return Err(ToolExecutionError::other(
						"`end` must be omitted when `op` is 'insert_before'",
					));
				}
				let text = edit.replacement.as_deref().ok_or_else(|| {
					ToolExecutionError::other("'insert_before' requires `replacement` text")
				})?;
				let pos = match require_start()? {
					LineAnchor::Bof => 0,
					LineAnchor::Eof => lines.len(),
					concrete => concrete.resolve_line(&lines)? - 1,
				};
				ResolvedEdit {
					lo: pos,
					hi: pos,
					new_lines: split_replacement(text),
				}
			}
			EditOp::InsertAfter => {
				if edit.end.is_some() {
					return Err(ToolExecutionError::other(
						"`end` must be omitted when `op` is 'insert_after'",
					));
				}
				let text = edit.replacement.as_deref().ok_or_else(|| {
					ToolExecutionError::other("'insert_after' requires `replacement` text")
				})?;
				let pos = match require_start()? {
					LineAnchor::Bof => 0,
					LineAnchor::Eof => lines.len(),
					concrete => concrete.resolve_line(&lines)?,
				};
				ResolvedEdit {
					lo: pos,
					hi: pos,
					new_lines: split_replacement(text),
				}
			}
			EditOp::Delete => {
				if edit.replacement.as_deref().is_some_and(|r| !r.is_empty()) {
					return Err(ToolExecutionError::other(
						"`replacement` must be omitted when `op` is 'delete'",
					));
				}
				let s_line = require_start()?.resolve_line(&lines)?;
				let e_line = match edit.end {
					Some(e) => e.resolve_line(&lines)?,
					None => s_line,
				};
				if e_line < s_line {
					return Err(ToolExecutionError::other(format!(
						"edit `end` line ({e_line}) is before `start` line ({s_line})"
					)));
				}
				ResolvedEdit {
					lo: s_line - 1,
					hi: e_line,
					new_lines: Vec::new(),
				}
			}
			EditOp::Replace => match require_start()? {
				LineAnchor::Bof => {
					if let Some(e) = edit.end
						&& e != LineAnchor::Bof
					{
						return Err(ToolExecutionError::other(
							"when `start` is 'BOF', `end` must be omitted or 'BOF'",
						));
					}
					let text = edit.replacement.as_deref().ok_or_else(|| {
						ToolExecutionError::other(
							"'BOF' insertion requires `replacement` text",
						)
					})?;
					ResolvedEdit {
						lo: 0,
						hi: 0,
						new_lines: split_replacement(text),
					}
				}
				LineAnchor::Eof => {
					if let Some(e) = edit.end
						&& e != LineAnchor::Eof
					{
						return Err(ToolExecutionError::other(
							"when `start` is 'EOF', `end` must be omitted or 'EOF'",
						));
					}
					let text = edit.replacement.as_deref().ok_or_else(|| {
						ToolExecutionError::other(
							"'EOF' insertion requires `replacement` text",
						)
					})?;
					ResolvedEdit {
						lo: lines.len(),
						hi: lines.len(),
						new_lines: split_replacement(text),
					}
				}
				concrete => {
					let s_line = concrete.resolve_line(&lines)?;
					let e_line = match edit.end {
						Some(e) => e.resolve_line(&lines)?,
						None => s_line,
					};
					if e_line < s_line {
						return Err(ToolExecutionError::other(format!(
							"edit `end` line ({e_line}) is before `start` line ({s_line})"
						)));
					}
					let new_lines = match &edit.replacement {
						Some(text) => split_replacement(text),
						None => Vec::new(),
					};
					ResolvedEdit {
						lo: s_line - 1,
						hi: e_line,
						new_lines,
					}
				}
			},
		};

		resolved_edits.push(resolved);
	}

	resolved_edits.sort_by_key(|e| (e.lo, e.hi));

	for pair in resolved_edits.windows(2) {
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

	let mut post_spans: Vec<(usize, usize)> = Vec::with_capacity(resolved_edits.len());
	let mut delta: isize = 0;
	for edit in &resolved_edits {
		let new_lo = (edit.lo as isize + delta) as usize;
		let new_hi = new_lo + edit.new_lines.len();
		post_spans.push((new_lo, new_hi));
		delta += edit.new_lines.len() as isize - (edit.hi - edit.lo) as isize;
	}

	let applied = resolved_edits.len();
	for edit in resolved_edits.into_iter().rev() {
		lines.splice(edit.lo..edit.hi, edit.new_lines);
	}

	let preview = build_post_edit_preview(&lines, &post_spans);

	let new_content = if lines.is_empty() {
		String::new()
	} else {
		let mut joined = lines.join(split.newline);
		if split.trailing_newline || was_empty {
			joined.push_str(split.newline);
		}
		joined
	};

	Ok(PatchOutcome {
		new_content,
		applied,
		total_lines: lines.len(),
		preview,
	})
}

pub(crate) fn build_post_edit_preview(
	lines: &[String],
	post_spans: &[(usize, usize)],
) -> String {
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
