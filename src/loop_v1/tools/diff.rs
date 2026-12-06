//! Unified diff calculation and workspace modification inspector (`workspace_diff`).
//!
//! One concern a file, under this one: `engine`, the line diff and the hunks it builds; the
//! tool that inspects the workspace against Git and the checkpoints is here.

use std::time::Duration;

use super::{
	checkpoint::CHECKPOINT_MGR,
	workspace::{
		MAX_TOOL_FILE_BYTES, active_verify_tracker, has_nul_byte, is_secret_path,
		read_bounded_bytes, resolve_workspace_path, workspace_root,
	},
};
use rig::tool::ToolExecutionError;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::process::Command;

mod engine;

pub use engine::{
	DiffHunk, DiffStatus, FileDiff, build_hunks, compute_line_diff, generate_file_diff,
};

const GIT_DIFF_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_DIFF_OUTPUT_CHARS: usize = 120_000;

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
}
