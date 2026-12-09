//! One edit resolved against the file's lines: the checks its operation makes, and the range
//! of lines it replaces with what it puts there.

use core::result::Result;

use rig::tool::ToolExecutionError;

use super::super::edit::{EditOp, LineEdit};
use crate::workspace::{LineAnchor, format_numbered_range};

/// An edit resolved against the lines it was given: the range it replaces, and what goes there.
pub(super) struct ResolvedEdit {
	pub(super) lo: usize,
	pub(super) hi: usize,
	pub(super) new_lines: Vec<String>,
}

/// The `start` anchor an operation needs, or the sentence that says it was left out.
fn require_start(edit: &LineEdit) -> Result<LineAnchor, ToolExecutionError> {
	edit.start.ok_or_else(|| {
		ToolExecutionError::other("`start` anchor is required for this edit operation")
	})
}

/// A replacement's text as lines, with the `\r` of any CRLF pair left out.
fn split_replacement(text: &str) -> Vec<String> {
	text.split('\n')
		.map(|line| line.strip_suffix('\r').unwrap_or(line).to_string())
		.collect()
}

/// Resolve one edit against `lines`, which it reads and never changes.
pub(super) fn resolve_edit(
	edit: &LineEdit,
	lines: &[String],
) -> Result<ResolvedEdit, ToolExecutionError> {
	match edit.op {
		EditOp::Append => resolve_append(edit, lines),
		EditOp::Sub => resolve_sub(edit, lines),
		EditOp::InsertBefore => resolve_insert_before(edit, lines),
		EditOp::InsertAfter => resolve_insert_after(edit, lines),
		EditOp::Delete => resolve_delete(edit, lines),
		EditOp::Replace => resolve_replace(edit, lines),
	}
}

/// `append`: new lines at the end of the file, with no anchor but `EOF`.
fn resolve_append(
	edit: &LineEdit,
	lines: &[String],
) -> Result<ResolvedEdit, ToolExecutionError> {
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
		.ok_or_else(|| ToolExecutionError::other("'append' requires `replacement` text"))?;
	Ok(ResolvedEdit {
		lo: lines.len(),
		hi: lines.len(),
		new_lines: split_replacement(text),
	})
}

/// `sub`: `find` text replaced inside the `start`..`end` lines, once or everywhere.
fn resolve_sub(edit: &LineEdit, lines: &[String]) -> Result<ResolvedEdit, ToolExecutionError> {
	let s_line = require_start(edit)?.resolve_line(lines)?;
	let e_line = match edit.end {
		Some(end) => end.resolve_line(lines)?,
		None => s_line,
	};
	if e_line < s_line {
		return Err(ToolExecutionError::other(format!(
			"edit `end` line ({e_line}) is before `start` line ({s_line})"
		)));
	}
	let needle_raw = edit
		.find
		.as_deref()
		.ok_or_else(|| ToolExecutionError::other("`op: 'sub'` requires `find` text"))?;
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
			format_numbered_range(lines, s_line, e_line)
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

	Ok(ResolvedEdit {
		lo: s_line - 1,
		hi: e_line,
		new_lines,
	})
}

/// `insert_before`: new lines in front of the `start` line, or at a file boundary.
fn resolve_insert_before(
	edit: &LineEdit,
	lines: &[String],
) -> Result<ResolvedEdit, ToolExecutionError> {
	if edit.end.is_some() {
		return Err(ToolExecutionError::other(
			"`end` must be omitted when `op` is 'insert_before'",
		));
	}
	let text = edit.replacement.as_deref().ok_or_else(|| {
		ToolExecutionError::other("'insert_before' requires `replacement` text")
	})?;
	let pos = match require_start(edit)? {
		LineAnchor::Bof => 0,
		LineAnchor::Eof => lines.len(),
		concrete => concrete.resolve_line(lines)? - 1,
	};
	Ok(ResolvedEdit {
		lo: pos,
		hi: pos,
		new_lines: split_replacement(text),
	})
}

/// `insert_after`: new lines behind the `start` line, or at a file boundary.
fn resolve_insert_after(
	edit: &LineEdit,
	lines: &[String],
) -> Result<ResolvedEdit, ToolExecutionError> {
	if edit.end.is_some() {
		return Err(ToolExecutionError::other(
			"`end` must be omitted when `op` is 'insert_after'",
		));
	}
	let text = edit.replacement.as_deref().ok_or_else(|| {
		ToolExecutionError::other("'insert_after' requires `replacement` text")
	})?;
	let pos = match require_start(edit)? {
		LineAnchor::Bof => 0,
		LineAnchor::Eof => lines.len(),
		concrete => concrete.resolve_line(lines)?,
	};
	Ok(ResolvedEdit {
		lo: pos,
		hi: pos,
		new_lines: split_replacement(text),
	})
}

/// `delete`: the `start`..`end` lines taken out, with nothing put in their place.
fn resolve_delete(
	edit: &LineEdit,
	lines: &[String],
) -> Result<ResolvedEdit, ToolExecutionError> {
	if edit.replacement.as_deref().is_some_and(|r| !r.is_empty()) {
		return Err(ToolExecutionError::other(
			"`replacement` must be omitted when `op` is 'delete'",
		));
	}
	let s_line = require_start(edit)?.resolve_line(lines)?;
	let e_line = match edit.end {
		Some(end) => end.resolve_line(lines)?,
		None => s_line,
	};
	if e_line < s_line {
		return Err(ToolExecutionError::other(format!(
			"edit `end` line ({e_line}) is before `start` line ({s_line})"
		)));
	}
	Ok(ResolvedEdit {
		lo: s_line - 1,
		hi: e_line,
		new_lines: Vec::new(),
	})
}

/// `replace`: the `start`..`end` lines swapped for `replacement`, or text put at a boundary.
fn resolve_replace(
	edit: &LineEdit,
	lines: &[String],
) -> Result<ResolvedEdit, ToolExecutionError> {
	match require_start(edit)? {
		LineAnchor::Bof => {
			if let Some(end) = edit.end
				&& end != LineAnchor::Bof
			{
				return Err(ToolExecutionError::other(
					"when `start` is 'BOF', `end` must be omitted or 'BOF'",
				));
			}
			let text = edit.replacement.as_deref().ok_or_else(|| {
				ToolExecutionError::other("'BOF' insertion requires `replacement` text")
			})?;
			Ok(ResolvedEdit {
				lo: 0,
				hi: 0,
				new_lines: split_replacement(text),
			})
		}
		LineAnchor::Eof => {
			if let Some(end) = edit.end
				&& end != LineAnchor::Eof
			{
				return Err(ToolExecutionError::other(
					"when `start` is 'EOF', `end` must be omitted or 'EOF'",
				));
			}
			let text = edit.replacement.as_deref().ok_or_else(|| {
				ToolExecutionError::other("'EOF' insertion requires `replacement` text")
			})?;
			Ok(ResolvedEdit {
				lo: lines.len(),
				hi: lines.len(),
				new_lines: split_replacement(text),
			})
		}
		concrete => {
			let s_line = concrete.resolve_line(lines)?;
			let e_line = match edit.end {
				Some(end) => end.resolve_line(lines)?,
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
			Ok(ResolvedEdit {
				lo: s_line - 1,
				hi: e_line,
				new_lines,
			})
		}
	}
}
