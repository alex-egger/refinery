//! The line diff: the edit script between two texts, the unified hunks built from it, and the
//! diff of a single file.

use std::cmp;

use crate::loop_v1::tools::workspace::split_file_lines;

/// Operation in a line-by-line diff edit script.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffOp<'a> {
	Keep(&'a str),
	Insert(&'a str),
	Delete(&'a str),
}

/// A contiguous unified diff hunk with line position anchors.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffHunk {
	pub old_start: usize,
	pub old_count: usize,
	pub new_start: usize,
	pub new_count: usize,
	pub lines: Vec<String>,
}

impl DiffHunk {
	pub fn render(&self) -> String {
		let mut out = format!(
			"@@ -{},{} +{},{} @@\n",
			self.old_start, self.old_count, self.new_start, self.new_count
		);
		for line in &self.lines {
			out.push_str(line);
			out.push('\n');
		}
		out
	}
}

/// Status of a file in a diff comparison.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffStatus {
	Modified,
	Added,
	Deleted,
}

/// Computed unified diff for a single file.
#[derive(Debug, Clone)]
pub struct FileDiff {
	pub path: String,
	pub status: DiffStatus,
	pub insertions: usize,
	pub deletions: usize,
	pub hunks: Vec<DiffHunk>,
}

impl FileDiff {
	pub fn render_stat(&self) -> String {
		let flag = match self.status {
			DiffStatus::Modified => "M",
			DiffStatus::Added => "A",
			DiffStatus::Deleted => "D",
		};
		format!(
			"  {flag} {} (+{}, -{})",
			self.path, self.insertions, self.deletions
		)
	}

	pub fn render_unified(&self) -> String {
		if self.hunks.is_empty() {
			return String::new();
		}
		let old_header = match self.status {
			DiffStatus::Added => "/dev/null".to_string(),
			_ => format!("a/{}", self.path),
		};
		let new_header = match self.status {
			DiffStatus::Deleted => "/dev/null".to_string(),
			_ => format!("b/{}", self.path),
		};

		let mut out = format!("--- {old_header}\n+++ {new_header}\n");
		for hunk in &self.hunks {
			out.push_str(&hunk.render());
		}
		out
	}
}

/// Compute the line-by-line edit script between `old_text` and `new_text`.
pub fn compute_line_diff<'a>(old_lines: &[&'a str], new_lines: &[&'a str]) -> Vec<DiffOp<'a>> {
	let n = old_lines.len();
	let m = new_lines.len();

	if n == 0 && m == 0 {
		return Vec::new();
	}
	if n == 0 {
		return new_lines.iter().map(|&l| DiffOp::Insert(l)).collect();
	}
	if m == 0 {
		return old_lines.iter().map(|&l| DiffOp::Delete(l)).collect();
	}

	// 1. Strip common prefix
	let mut prefix_len = 0;
	while prefix_len < n && prefix_len < m && old_lines[prefix_len] == new_lines[prefix_len] {
		prefix_len += 1;
	}

	// 2. Strip common suffix
	let mut suffix_len = 0;
	while suffix_len < (n - prefix_len)
		&& suffix_len < (m - prefix_len)
		&& old_lines[n - 1 - suffix_len] == new_lines[m - 1 - suffix_len]
	{
		suffix_len += 1;
	}

	let old_mid = &old_lines[prefix_len..n - suffix_len];
	let new_mid = &new_lines[prefix_len..m - suffix_len];

	let mut ops = Vec::with_capacity(n + m);

	// Push prefix
	for &l in &old_lines[..prefix_len] {
		ops.push(DiffOp::Keep(l));
	}

	// Compute LCS on middle section
	let mid_n = old_mid.len();
	let mid_m = new_mid.len();

	const MAX_LCS_CELLS: usize = 4_000_000;

	if mid_n == 0 {
		for &l in new_mid {
			ops.push(DiffOp::Insert(l));
		}
	} else if mid_m == 0 {
		for &l in old_mid {
			ops.push(DiffOp::Delete(l));
		}
	} else if mid_n.saturating_mul(mid_m) > MAX_LCS_CELLS {
		for &l in old_mid {
			ops.push(DiffOp::Delete(l));
		}
		for &l in new_mid {
			ops.push(DiffOp::Insert(l));
		}
	} else {
		let stride = mid_m + 1;
		let mut table = vec![0u32; (mid_n + 1) * stride];
		for (i, &old_line) in old_mid.iter().enumerate() {
			let row = (i + 1) * stride;
			let prev_row = i * stride;
			for (j, &new_line) in new_mid.iter().enumerate() {
				if old_line == new_line {
					table[row + (j + 1)] = table[prev_row + j] + 1;
				} else {
					table[row + (j + 1)] = cmp::max(table[row + j], table[prev_row + (j + 1)]);
				}
			}
		}

		// Backtrack through table to produce middle edit operations
		let mut i = mid_n;
		let mut j = mid_m;
		let mut mid_ops = Vec::new();

		while i > 0 || j > 0 {
			if i > 0 && j > 0 && old_mid[i - 1] == new_mid[j - 1] {
				mid_ops.push(DiffOp::Keep(old_mid[i - 1]));
				i -= 1;
				j -= 1;
			} else if j > 0
				&& (i == 0 || table[i * stride + (j - 1)] >= table[(i - 1) * stride + j])
			{
				mid_ops.push(DiffOp::Insert(new_mid[j - 1]));
				j -= 1;
			} else if i > 0 {
				mid_ops.push(DiffOp::Delete(old_mid[i - 1]));
				i -= 1;
			}
		}
		mid_ops.reverse();
		ops.extend(mid_ops);
	}

	// Push suffix
	for &l in &old_lines[n - suffix_len..] {
		ops.push(DiffOp::Keep(l));
	}

	ops
}

/// Group diff operations into unified diff hunks with surrounding context lines.
pub fn build_hunks(ops: &[DiffOp<'_>], context: usize) -> (Vec<DiffHunk>, usize, usize) {
	let mut insertions = 0usize;
	let mut deletions = 0usize;

	// Calculate line indices for each operation
	let mut old_idx = 1usize;
	let mut new_idx = 1usize;
	let mut annotated = Vec::with_capacity(ops.len());

	for &op in ops {
		match op {
			DiffOp::Keep(text) => {
				annotated.push((DiffOp::Keep(text), old_idx, new_idx));
				old_idx += 1;
				new_idx += 1;
			}
			DiffOp::Delete(text) => {
				deletions += 1;
				annotated.push((DiffOp::Delete(text), old_idx, new_idx));
				old_idx += 1;
			}
			DiffOp::Insert(text) => {
				insertions += 1;
				annotated.push((DiffOp::Insert(text), old_idx, new_idx));
				new_idx += 1;
			}
		}
	}

	if insertions == 0 && deletions == 0 {
		return (Vec::new(), 0, 0);
	}

	// Find changed ranges
	let mut change_ranges: Vec<(usize, usize)> = Vec::new(); // indices in annotated
	let mut in_change = false;
	let mut start = 0;

	for (i, (op, _, _)) in annotated.iter().enumerate() {
		let is_change = !matches!(op, DiffOp::Keep(_));
		if is_change && !in_change {
			in_change = true;
			start = i;
		} else if !is_change && in_change {
			in_change = false;
			change_ranges.push((start, i));
		}
	}
	if in_change {
		change_ranges.push((start, annotated.len()));
	}

	if change_ranges.is_empty() {
		return (Vec::new(), insertions, deletions);
	}

	// Expand ranges by `context` and merge overlapping ranges
	let total = annotated.len();
	let mut merged_spans: Vec<(usize, usize)> = Vec::new();

	for (ch_start, ch_end) in change_ranges {
		let lo = ch_start.saturating_sub(context);
		let hi = cmp::min(ch_end + context, total);

		if let Some(prev) = merged_spans.last_mut() {
			if lo <= prev.1 {
				prev.1 = cmp::max(prev.1, hi);
			} else {
				merged_spans.push((lo, hi));
			}
		} else {
			merged_spans.push((lo, hi));
		}
	}

	// Materialize hunks from merged spans
	let mut hunks = Vec::with_capacity(merged_spans.len());

	for (lo, hi) in merged_spans {
		let mut hunk_lines = Vec::with_capacity(hi - lo);
		let mut old_count = 0;
		let mut new_count = 0;
		let old_start = annotated[lo].1;
		let new_start = annotated[lo].2;

		for (op, _, _) in &annotated[lo..hi] {
			match op {
				DiffOp::Keep(text) => {
					old_count += 1;
					new_count += 1;
					hunk_lines.push(format!(" {text}"));
				}
				DiffOp::Delete(text) => {
					old_count += 1;
					hunk_lines.push(format!("-{text}"));
				}
				DiffOp::Insert(text) => {
					new_count += 1;
					hunk_lines.push(format!("+{text}"));
				}
			}
		}

		hunks.push(DiffHunk {
			old_start,
			old_count,
			new_start,
			new_count,
			lines: hunk_lines,
		});
	}

	(hunks, insertions, deletions)
}

/// Compute full FileDiff between old and new text.
pub fn generate_file_diff(
	path: &str,
	old_text: Option<&str>,
	new_text: Option<&str>,
	context: usize,
) -> Option<FileDiff> {
	match (old_text, new_text) {
		(None, None) => None,
		(Some(old), None) => {
			let old_split = split_file_lines(old);
			let ops = compute_line_diff(&old_split.lines, &[]);
			let (hunks, ins, dels) = build_hunks(&ops, context);
			Some(FileDiff {
				path: path.to_string(),
				status: DiffStatus::Deleted,
				insertions: ins,
				deletions: dels,
				hunks,
			})
		}
		(None, Some(new)) => {
			let new_split = split_file_lines(new);
			let ops = compute_line_diff(&[], &new_split.lines);
			let (hunks, ins, dels) = build_hunks(&ops, context);
			Some(FileDiff {
				path: path.to_string(),
				status: DiffStatus::Added,
				insertions: ins,
				deletions: dels,
				hunks,
			})
		}
		(Some(old), Some(new)) => {
			if old == new {
				return None;
			}
			let old_split = split_file_lines(old);
			let new_split = split_file_lines(new);
			let ops = compute_line_diff(&old_split.lines, &new_split.lines);
			let (hunks, ins, dels) = build_hunks(&ops, context);
			if hunks.is_empty() {
				None
			} else {
				Some(FileDiff {
					path: path.to_string(),
					status: DiffStatus::Modified,
					insertions: ins,
					deletions: dels,
					hunks,
				})
			}
		}
	}
}
#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn test_identical_texts_produce_no_diff() {
		let text = "alpha\nbeta\ngamma\n";
		let diff = generate_file_diff("test.txt", Some(text), Some(text), 3);
		assert!(diff.is_none());
	}

	#[test]
	fn test_insertion_diff() {
		let old = "alpha\nbeta\n";
		let new = "alpha\nmiddle\nbeta\n";
		let diff = generate_file_diff("test.txt", Some(old), Some(new), 3).unwrap();
		assert_eq!(diff.insertions, 1);
		assert_eq!(diff.deletions, 0);
		assert_eq!(diff.status, DiffStatus::Modified);
		let rendered = diff.render_unified();
		assert!(rendered.contains("+middle"));
	}

	#[test]
	fn test_deletion_diff() {
		let old = "alpha\nmiddle\nbeta\n";
		let new = "alpha\nbeta\n";
		let diff = generate_file_diff("test.txt", Some(old), Some(new), 3).unwrap();
		assert_eq!(diff.insertions, 0);
		assert_eq!(diff.deletions, 1);
		let rendered = diff.render_unified();
		assert!(rendered.contains("-middle"));
	}

	#[test]
	fn test_new_file_diff() {
		let new = "new line 1\nnew line 2\n";
		let diff = generate_file_diff("new.txt", None, Some(new), 3).unwrap();
		assert_eq!(diff.status, DiffStatus::Added);
		assert_eq!(diff.insertions, 2);
		assert_eq!(diff.deletions, 0);
		let rendered = diff.render_unified();
		assert!(rendered.contains("--- /dev/null"));
		assert!(rendered.contains("+++ b/new.txt"));
	}

	#[test]
	fn test_deleted_file_diff() {
		let old = "old line 1\nold line 2\n";
		let diff = generate_file_diff("old.txt", Some(old), None, 3).unwrap();
		assert_eq!(diff.status, DiffStatus::Deleted);
		assert_eq!(diff.insertions, 0);
		assert_eq!(diff.deletions, 2);
		let rendered = diff.render_unified();
		assert!(rendered.contains("--- a/old.txt"));
		assert!(rendered.contains("+++ /dev/null"));
	}

	#[test]
	fn test_diff_crlf_handling() {
		let old = "line 1\r\nline 2\r\nline 3\r\n";
		let new = "line 1\nmodified 2\nline 3\n";
		let diff = generate_file_diff("crlf.txt", Some(old), Some(new), 1).unwrap();
		assert_eq!(diff.insertions, 1);
		assert_eq!(diff.deletions, 1);
		let rendered = diff.render_unified();
		assert!(rendered.contains("-line 2"));
		assert!(rendered.contains("+modified 2"));
	}

	#[test]
	fn test_diff_discontinuous_hunks() {
		let mut old_lines = Vec::new();
		for i in 1..=40 {
			old_lines.push(format!("line {i}"));
		}
		let mut new_lines = old_lines.clone();
		new_lines[3] = "line 4 changed".to_string();
		new_lines[35] = "line 36 changed".to_string();

		let old_text = old_lines.join("\n") + "\n";
		let new_text = new_lines.join("\n") + "\n";

		let diff =
			generate_file_diff("discont.txt", Some(&old_text), Some(&new_text), 2).unwrap();
		assert_eq!(diff.hunks.len(), 2);
		assert_eq!(diff.insertions, 2);
		assert_eq!(diff.deletions, 2);
	}

	#[test]
	fn test_diff_large_divergent_lines_fallback() {
		let old_lines: Vec<String> = (0..2100).map(|i| format!("old line {i}")).collect();
		let new_lines: Vec<String> = (0..2100).map(|i| format!("new line {i}")).collect();
		let old_refs: Vec<&str> = old_lines.iter().map(|s| s.as_str()).collect();
		let new_refs: Vec<&str> = new_lines.iter().map(|s| s.as_str()).collect();

		let ops = compute_line_diff(&old_refs, &new_refs);
		assert_eq!(ops.len(), 4200);
		assert!(matches!(ops[0], DiffOp::Delete(_)));
		assert!(matches!(ops[2100], DiffOp::Insert(_)));
	}
}
