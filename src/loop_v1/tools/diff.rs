//! Unified diff calculation and workspace modification inspector (`workspace_diff`).

use core::result::Result;
use std::{cmp, time::Duration};

use super::{
	checkpoint::CHECKPOINT_MGR,
	workspace::{
		MAX_TOOL_FILE_BYTES, active_verify_tracker, has_nul_byte, is_secret_path,
		read_bounded_bytes, resolve_workspace_path, split_file_lines, workspace_root,
	},
};
use rig::tool::ToolExecutionError;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::process::Command;

const GIT_DIFF_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_DIFF_OUTPUT_CHARS: usize = 120_000;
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

#[derive(Debug, Clone, Default, Deserialize)]
pub struct WorkspaceDiffArgs {
	#[serde(default)]
	pub path: Option<String>,
	#[serde(default)]
	pub target: Option<String>,
	#[serde(default)]
	pub stat: Option<bool>,
	#[serde(default)]
	pub context: Option<usize>,
}

pub struct WorkspaceDiff;

impl rig::tool::Tool for WorkspaceDiff {
	const NAME: &'static str = "workspace_diff";
	type Error = ToolExecutionError;
	type Args = WorkspaceDiffArgs;
	type Output = String;

	fn description(&self) -> String {
		"Inspect unified diff of workspace modifications. Supports 'path', 'target' ('git' or checkpoint name), and 'stat'.".to_string()
	}

	fn parameters(&self) -> Value {
		json!({
			"type": "object",
			"properties": {
				"path": {
					"type": "string",
					"description": "Optional file or directory path to diff"
				},
				"target": {
					"type": "string",
					"description": "Optional target: 'git' or checkpoint name. Omitted: nonempty Git diff, else latest checkpoint. Explicit 'git' never falls back and excludes untracked files."
				},
				"stat": {
					"type": "boolean",
					"description": "Summary only with line counts (default: false)"
				},
				"context": {
					"type": "integer",
					"minimum": 0,
					"maximum": 10,
					"description": "Context lines (default: 3)"
				}
			}
		})
	}

	async fn call(
		&self,
		_ctx: &mut rig::tool::ToolContext,
		args: Self::Args,
	) -> Result<Self::Output, Self::Error> {
		workspace_diff_exec(args).await
	}
}

fn should_fall_back_to_checkpoint(target: &str, git_output: &str) -> bool {
	target.is_empty() && git_output.trim().is_empty()
}

pub(crate) async fn workspace_diff_exec(
	args: WorkspaceDiffArgs,
) -> Result<String, ToolExecutionError> {
	let context_lines = args.context.unwrap_or(3).min(10);
	let only_stat = args.stat.unwrap_or(false);

	if let Some(raw_path) = args.path.as_deref()
		&& !raw_path.trim().is_empty()
	{
		let _ = resolve_workspace_path(raw_path)?;
	}
	let target_str = args.target.as_deref().unwrap_or("").trim();
	if !target_str.is_empty() && target_str != "git" {
		return diff_against_checkpoint(
			target_str,
			args.path.as_deref(),
			context_lines,
			only_stat,
		);
	}

	// An omitted target may fall back to a checkpoint. An explicit Git target
	// must never change comparison baselines merely because its diff is empty.
	match run_git_diff(args.path.as_deref(), context_lines, only_stat).await {
		Ok(git_out) if should_fall_back_to_checkpoint(target_str, &git_out) => {}
		Ok(git_out) if git_out.trim().is_empty() => {
			return Ok(
				"workspace_diff: 0 tracked modifications relative to Git; untracked files are not included ✓"
					.to_string(),
			);
		}
		Ok(git_out) => return Ok(git_out),
		Err(error) if target_str == "git" => return Err(error),
		Err(_) => {}
	}

	// 3. Fallback: diff against latest saved checkpoint if present
	if let Some(latest_cp_name) = CHECKPOINT_MGR.latest_checkpoint_name() {
		return diff_against_checkpoint(
			&latest_cp_name,
			args.path.as_deref(),
			context_lines,
			only_stat,
		);
	}

	// 4. If neither git changes nor checkpoints exist, check if there are pending unverified changes
	let tracker = active_verify_tracker();
	if tracker.needs_verification()
		&& let Some((files, _, _)) = tracker.pending_summary()
	{
		return Ok(format!(
			"workspace_diff: no checkpoints or git diff available, but {} file(s) modified in active session:\n  • {}",
			files.len(),
			files.join("\n  • ")
		));
	}

	Ok("workspace_diff: 0 modifications detected ✓".to_string())
}

async fn run_git_diff(
	path_filter: Option<&str>,
	context: usize,
	stat: bool,
) -> Result<String, ToolExecutionError> {
	let mut cmd = Command::new("git");
	cmd.current_dir(workspace_root());
	cmd.kill_on_drop(true);
	cmd.arg("diff");

	if stat {
		cmd.arg("--stat");
	} else {
		cmd.arg(format!("-U{context}"));
	}

	if let Some(p) = path_filter.filter(|s| !s.trim().is_empty()) {
		cmd.arg("--").arg(p);
	} else {
		cmd.arg("--")
			.arg(".")
			.arg(":(exclude).env")
			.arg(":(exclude).env.*")
			.arg(":(exclude)*.pem")
			.arg(":(exclude)*.key");
	}

	let out = tokio::time::timeout(GIT_DIFF_TIMEOUT, cmd.output())
		.await
		.map_err(|_| {
			ToolExecutionError::other(format!(
				"git diff timed out after {}s",
				GIT_DIFF_TIMEOUT.as_secs()
			))
		})?
		.map_err(|e| ToolExecutionError::other(e.to_string()))?;
	if !out.status.success() {
		return Err(ToolExecutionError::other("git diff failed"));
	}

	let diff_text = truncate_diff_output(String::from_utf8_lossy(&out.stdout).trim());
	if diff_text.is_empty() {
		Ok(String::new())
	} else {
		Ok(format!("git diff:\n{diff_text}"))
	}
}

fn truncate_diff_output(text: &str) -> String {
	if text.len() <= MAX_DIFF_OUTPUT_CHARS {
		return text.to_string();
	}
	let mut cut = MAX_DIFF_OUTPUT_CHARS;
	while cut > 0 && !text.is_char_boundary(cut) {
		cut -= 1;
	}
	format!(
		"{}\n... [diff output truncated at {} KiB — pass `stat: true` or narrow `path`]",
		&text[..cut],
		MAX_DIFF_OUTPUT_CHARS / 1024
	)
}

fn diff_against_checkpoint(
	checkpoint_name: &str,
	path_filter: Option<&str>,
	context: usize,
	stat: bool,
) -> Result<String, ToolExecutionError> {
	let active_root = workspace_root();
	let root = active_root.as_path();
	let (cp_name, files_map) = CHECKPOINT_MGR.get_checkpoint_files(checkpoint_name)?;
	let provenance = CHECKPOINT_MGR.get_checkpoint_provenance(Some(checkpoint_name))?;

	let added = CHECKPOINT_MGR.get_checkpoint_added_files(checkpoint_name)?;

	let mut file_diffs: Vec<FileDiff> = Vec::new();
	let mut total_ins = 0;
	let mut total_dels = 0;

	for (rel_path, maybe_bytes) in &files_map {
		if let Some(filter) = path_filter
			&& !rel_path.starts_with(filter)
			&& !filter.starts_with(rel_path)
		{
			continue;
		}

		let abs_path = root.join(rel_path);
		if is_secret_path(&abs_path) {
			continue;
		}
		let old_text = maybe_bytes
			.as_deref()
			.and_then(|b| std::str::from_utf8(b).ok());
		let new_bytes = read_bounded_bytes(&abs_path, MAX_TOOL_FILE_BYTES).ok();
		let new_text = new_bytes
			.as_deref()
			.and_then(|b| std::str::from_utf8(b).ok());

		let is_binary = maybe_bytes.as_deref().map(has_nul_byte).unwrap_or(false)
			|| new_bytes.as_deref().map(has_nul_byte).unwrap_or(false);

		if is_binary {
			if maybe_bytes.as_deref() != new_bytes.as_deref() {
				file_diffs.push(FileDiff {
					path: rel_path.clone(),
					status: DiffStatus::Modified,
					insertions: 0,
					deletions: 0,
					hunks: vec![DiffHunk {
						old_start: 0,
						old_count: 0,
						new_start: 0,
						new_count: 0,
						lines: vec![" Binary files differ".to_string()],
					}],
				});
			}
			continue;
		}
		if let Some(fd) = generate_file_diff(rel_path, old_text, new_text, context) {
			total_ins += fd.insertions;
			total_dels += fd.deletions;
			file_diffs.push(fd);
		}
	}

	for rel_path in &added.paths {
		if let Some(filter) = path_filter
			&& !rel_path.starts_with(filter)
			&& !filter.starts_with(rel_path)
		{
			continue;
		}
		let abs_path = root.join(rel_path);
		if is_secret_path(&abs_path) {
			continue;
		}
		let new_bytes = read_bounded_bytes(&abs_path, MAX_TOOL_FILE_BYTES).ok();
		if new_bytes.as_deref().map(has_nul_byte).unwrap_or(false) {
			continue;
		}
		let new_text = new_bytes
			.as_deref()
			.and_then(|b| std::str::from_utf8(b).ok());
		if let Some(fd) = generate_file_diff(rel_path, None, new_text, context) {
			total_ins += fd.insertions;
			total_dels += fd.deletions;
			file_diffs.push(fd);
		}
	}

	if file_diffs.is_empty() {
		return Ok(format!(
			"workspace_diff: 0 modifications relative to checkpoint '{cp_name}' ✓{}",
			provenance.suffix()
		));
	}

	let noun = if file_diffs.len() == 1 {
		"file"
	} else {
		"files"
	};
	let omitted_note = added.omission_note();
	let suffix = if omitted_note.is_empty() {
		String::new()
	} else {
		format!(" {omitted_note}")
	};
	let summary = format!(
		"workspace diff vs '{}' ({} {noun} changed, {} insertions(+), {} deletions(-)):{suffix}{}\n",
		cp_name,
		file_diffs.len(),
		total_ins,
		total_dels,
		provenance.suffix()
	);

	if stat {
		let stat_lines: Vec<String> = file_diffs.iter().map(|f| f.render_stat()).collect();
		Ok(truncate_diff_output(&format!(
			"{summary}{}",
			stat_lines.join("\n")
		)))
	} else {
		// Each unified file header already carries its path and hunk counts; printing
		// the stat lines again here would duplicate a header before every file.
		let mut full = format!("{summary}\n");
		for fd in &file_diffs {
			full.push_str(&fd.render_unified());
		}
		Ok(truncate_diff_output(full.trim_end()))
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::loop_v1::tools::workspace::{SwarmTaskContext, with_task_workspace};
	use std::fs;
	use std::sync::atomic::{AtomicUsize, Ordering};

	static DIFF_ADDED_SEQ: AtomicUsize = AtomicUsize::new(1);

	#[test]
	fn checkpoint_fallback_requires_an_implicit_target_and_empty_git_diff() {
		assert!(should_fall_back_to_checkpoint("", ""));
		assert!(should_fall_back_to_checkpoint("", " \n"));
		assert!(!should_fall_back_to_checkpoint("git", ""));
		assert!(!should_fall_back_to_checkpoint("", "git diff:\n"));
	}

	#[tokio::test]
	async fn checkpoint_diff_includes_added_files_without_duplicate_stat_header() {
		let root = std::env::temp_dir().join(format!(
			"workspace-diff-added-{}-{}",
			std::process::id(),
			DIFF_ADDED_SEQ.fetch_add(1, Ordering::Relaxed)
		));
		let _ = fs::remove_dir_all(&root);
		fs::create_dir_all(root.join("src")).unwrap();
		fs::write(root.join("src/tracked.rs"), "fn tracked() {}\n").unwrap();
		let name = format!(
			"diff-added-{}-{}",
			std::process::id(),
			DIFF_ADDED_SEQ.fetch_add(1, Ordering::Relaxed)
		);

		let ctx = SwarmTaskContext::new_root(1, 4).with_worktree(root.clone());
		with_task_workspace(ctx, async {
			CHECKPOINT_MGR.save(Some(&name), None, None).unwrap();
			fs::write(root.join("src/tracked.rs"), "fn tracked_changed() {}\n").unwrap();
			fs::write(root.join("src/added.rs"), "pub fn fresh() {}\n").unwrap();

			let full = workspace_diff_exec(WorkspaceDiffArgs {
				target: Some(name.clone()),
				..Default::default()
			})
			.await
			.unwrap();
			assert!(full.contains("+++ b/src/added.rs"), "{full}");
			assert!(full.contains("+pub fn fresh()"), "{full}");
			assert!(full.contains("--- a/src/tracked.rs"), "{full}");
			assert!(
				!full.contains("  A src/added.rs"),
				"stat header duplicated: {full}"
			);
			assert!(
				!full.contains("  M src/tracked.rs"),
				"stat header duplicated: {full}"
			);

			let stat = workspace_diff_exec(WorkspaceDiffArgs {
				target: Some(name.clone()),
				stat: Some(true),
				..Default::default()
			})
			.await
			.unwrap();
			assert!(stat.contains("  A src/added.rs"), "{stat}");
			assert!(stat.contains("  M src/tracked.rs"), "{stat}");
		})
		.await;

		let _ = fs::remove_dir_all(&root);
	}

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

	#[tokio::test]
	async fn test_workspace_diff_exec_against_checkpoint() {
		// Save a named checkpoint
		let cp = CHECKPOINT_MGR
			.save(Some("diff-unit-test"), Some("for testing"), None)
			.unwrap();
		assert_eq!(cp.name, "diff-unit-test");

		let args = WorkspaceDiffArgs {
			target: Some("diff-unit-test".to_string()),
			stat: Some(true),
			..Default::default()
		};

		let res = workspace_diff_exec(args).await.unwrap();
		assert!(res.contains("0 modifications relative to checkpoint 'diff-unit-test'"));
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
