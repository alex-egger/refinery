//! Managed worktree registry (listing/removal) and merged-worktree pruning.

use crate::loop_v1::paths::CanonicalizeExt;
use std::{
	collections::BTreeSet,
	fs,
	path::{Path, PathBuf},
};

use super::{
	git::{GIT_ADMIN_LOCK, run_git},
	naming::REFINERY_BRANCH,
	repo::{REFINERY_DIR_NAME, resolve_repo_layout},
	status::{summarize_status, worktree_status},
	types::{ManagedWorktreeInfo, WorktreeMergeClass},
};

/// Remove a task's Git worktree directory and optionally delete its `loop/task-*` branch.
///
/// This is the non-destructive path used by normal task completion and Refinery cleanup: a
/// dirty worktree or an unmerged branch is preserved and reported as an error. Explicitly
/// destructive cleanup is only available through [`prune_managed_worktrees`] with `force_all`.
pub fn remove_task_worktree(
	host_workspace: &Path,
	wt_git_root: &Path,
	branch: Option<&str>,
	delete_branch: bool,
) -> Result<(), String> {
	remove_task_worktree_impl(host_workspace, wt_git_root, branch, delete_branch, false)
}

fn remove_task_worktree_impl(
	host_workspace: &Path,
	wt_git_root: &Path,
	branch: Option<&str>,
	delete_branch: bool,
	force: bool,
) -> Result<(), String> {
	let layout = resolve_repo_layout(host_workspace)?;
	let _guard = GIT_ADMIN_LOCK.lock().unwrap_or_else(|e| e.into_inner());

	let managed_branch = branch.filter(|br| br.starts_with("loop/") && *br != REFINERY_BRANCH);
	let branch_to_delete = if delete_branch { managed_branch } else { None };

	let path_exists = wt_git_root.exists();
	if path_exists && !force {
		let status = worktree_status(wt_git_root).map_err(|e| {
			format!(
				"cannot verify worktree {} before removal: {e}",
				wt_git_root.display()
			)
		})?;
		if !status.trim().is_empty() {
			return Err(format!(
				"refusing to remove dirty worktree {} (preserved): {}",
				wt_git_root.display(),
				summarize_status(&status)
			));
		}
	}

	// Check branch safety before any destructive action so a failed cleanup leaves both the
	// worktree and the branch intact for the caller to inspect or retry.
	if !force
		&& let Some(br) = branch_to_delete
		&& branch_exists(&layout.git_root, br)?
		&& !branch_is_merged(&layout.git_root, br)?
	{
		return Err(format!(
			"refusing to delete unmerged branch `{br}` (worktree {} preserved)",
			wt_git_root.display()
		));
	}

	if path_exists {
		let wt_str = wt_git_root.to_string_lossy().into_owned();
		let mut args = vec!["worktree", "remove"];
		if force {
			args.push("--force");
		}
		args.push(wt_str.as_str());

		let git_error = match run_git(&layout.git_root, &args) {
			Ok(_) => None,
			Err(e) if force => Some(e),
			Err(e) => {
				return Err(format!(
					"failed to remove worktree {}: {e}",
					wt_git_root.display()
				));
			}
		};
		if force && wt_git_root.exists() {
			fs::remove_dir_all(wt_git_root).map_err(|e| match git_error {
				Some(git_error) => format!(
					"failed to remove worktree {} (git: {git_error}; filesystem: {e})",
					wt_git_root.display()
				),
				None => format!(
					"failed to remove worktree directory {}: {e}",
					wt_git_root.display()
				),
			})?;
		}
		if wt_git_root.exists() {
			return Err(format!(
				"worktree {} still exists after removal",
				wt_git_root.display()
			));
		}
	}

	run_git(&layout.git_root, &["worktree", "prune"]).map_err(|e| {
		format!(
			"failed to prune stale worktrees after removing {}: {e}",
			wt_git_root.display()
		)
	})?;

	if let Some(br) = branch_to_delete
		&& branch_exists(&layout.git_root, br)?
	{
		let flag = if force { "-D" } else { "-d" };
		run_git(&layout.git_root, &["branch", flag, br]).map_err(|e| {
			format!("failed to delete branch `{br}` after worktree cleanup: {e}")
		})?;
	}

	Ok(())
}

fn branch_exists(git_root: &Path, branch: &str) -> Result<bool, String> {
	let refname = format!("refs/heads/{branch}");
	let raw = run_git(
		git_root,
		&["for-each-ref", "--format=%(refname:short)", &refname],
	)?;
	Ok(raw.lines().any(|line| line.trim() == branch))
}

fn branch_is_merged(git_root: &Path, branch: &str) -> Result<bool, String> {
	let raw = run_git(git_root, &["branch", "--merged", "HEAD"])?;
	Ok(raw
		.lines()
		.any(|line| line.trim().trim_start_matches(['*', '+']).trim() == branch))
}

/// Classify every managed branch against `HEAD` in a single Git call.
///
/// A failed classification is retained as `Err` so callers fall back to `Unknown` (actionable)
/// instead of assuming a branch is merged. No branch deletion or other Git mutation occurs here.
fn merged_branch_set(git_root: &Path) -> Result<BTreeSet<String>, String> {
	let raw = run_git(git_root, &["branch", "--merged", "HEAD"])?;
	Ok(raw
		.lines()
		.map(|line| {
			line.trim()
				.trim_start_matches(['*', '+'])
				.trim()
				.to_string()
		})
		.filter(|branch| !branch.is_empty())
		.collect())
}

fn classify_merge_class(
	merged: &Result<BTreeSet<String>, String>,
	branch: &str,
) -> WorktreeMergeClass {
	match merged {
		Ok(set) if !branch.is_empty() && branch != "(detached)" => {
			if set.contains(branch) {
				WorktreeMergeClass::Merged
			} else {
				WorktreeMergeClass::Candidate
			}
		}
		_ => WorktreeMergeClass::Unknown,
	}
}

/// A managed worktree needs operator attention when it is a non-Refinery branch whose merge
/// state is either provably unmerged (`candidate`) or could not be established (`unknown`).
pub(crate) fn worktree_is_actionable(info: &ManagedWorktreeInfo) -> bool {
	!info.is_refinery
		&& matches!(
			info.merge_class,
			WorktreeMergeClass::Candidate | WorktreeMergeClass::Unknown
		)
}

/// List all active `.loop-worktrees/*` Git worktrees managed for this repository.
pub fn list_managed_worktrees(
	host_workspace: &Path,
) -> Result<Vec<ManagedWorktreeInfo>, String> {
	let layout = resolve_repo_layout(host_workspace)?;
	let raw = run_git(&layout.git_root, &["worktree", "list", "--porcelain"])?;
	// One ancestry query for every worktree in this registry. If it fails, every entry is
	// classified `Unknown` (and stays actionable) rather than being reported as landed.
	let merged = merged_branch_set(&layout.git_root);
	let base_canon = layout
		.worktrees_base
		.canonicalize_plain()
		.unwrap_or_else(|_| layout.worktrees_base.clone());

	let mut results = Vec::new();
	let mut cur_path: Option<PathBuf> = None;
	let mut cur_head = String::new();
	let mut cur_branch = String::new();

	let flush = |path: Option<PathBuf>,
	             head: &str,
	             branch: &str,
	             out: &mut Vec<ManagedWorktreeInfo>| {
		let Some(p) = path else {
			return;
		};
		let p_canon = p.canonicalize_plain().unwrap_or_else(|_| p.clone());
		if !p_canon.starts_with(&base_canon) && !p.starts_with(&layout.worktrees_base) {
			return;
		}
		let short_branch = branch
			.strip_prefix("refs/heads/")
			.unwrap_or(branch)
			.to_string();
		let is_refinery = short_branch == REFINERY_BRANCH
			|| p.file_name().and_then(|n| n.to_str()) == Some(REFINERY_DIR_NAME);
		let dirty = run_git(&p_canon, &["status", "--porcelain"])
			.map(|s| !s.trim().is_empty())
			.unwrap_or(false);
		let merge_class = classify_merge_class(&merged, &short_branch);
		out.push(ManagedWorktreeInfo {
			path: p_canon,
			branch: if short_branch.is_empty() {
				"(detached)".to_string()
			} else {
				short_branch
			},
			head_sha: head.chars().take(12).collect(),
			is_refinery,
			dirty,
			merge_class,
		});
	};

	for line in raw.lines() {
		if line.trim().is_empty() {
			flush(cur_path.take(), &cur_head, &cur_branch, &mut results);
			cur_head.clear();
			cur_branch.clear();
			continue;
		}
		if let Some(rest) = line.strip_prefix("worktree ") {
			cur_path = Some(PathBuf::from(rest.trim()));
		} else if let Some(rest) = line.strip_prefix("HEAD ") {
			cur_head = rest.trim().to_string();
		} else if let Some(rest) = line.strip_prefix("branch ") {
			cur_branch = rest.trim().to_string();
		}
	}
	flush(cur_path.take(), &cur_head, &cur_branch, &mut results);

	Ok(results)
}

/// Prune clean or already-merged `.loop-worktrees/*` worktrees and `loop/task-*` branches.
pub fn prune_managed_worktrees(
	host_workspace: &Path,
	force_all: bool,
) -> Result<usize, String> {
	let layout = resolve_repo_layout(host_workspace)?;
	let entries = list_managed_worktrees(host_workspace)?;
	let merged_raw =
		run_git(&layout.git_root, &["branch", "--merged", "HEAD"]).unwrap_or_default();
	let merged_branches: Vec<&str> = merged_raw
		.lines()
		.map(|l| {
			l.trim()
				.trim_start_matches('*')
				.trim()
				.trim_start_matches('+')
				.trim()
		})
		.filter(|l| !l.is_empty())
		.collect();

	let mut removed = 0usize;
	for wt in entries {
		if wt.is_refinery && !force_all {
			continue;
		}
		let is_merged = merged_branches.contains(&wt.branch.as_str());
		if force_all || (!wt.dirty && is_merged) {
			remove_task_worktree_impl(
				host_workspace,
				&wt.path,
				Some(&wt.branch),
				true,
				force_all,
			)?;
			removed += 1;
		}
	}

	// Also clean up any leftover `loop/task-*` branches already merged into HEAD.
	for br in merged_branches {
		if br.starts_with("loop/task-") {
			let _ = run_git(&layout.git_root, &["branch", "-d", br]);
		}
	}
	let _ = run_git(&layout.git_root, &["worktree", "prune"]);
	Ok(removed)
}

#[cfg(test)]
mod compact_classification_tests {
	use super::*;

	fn info(merge_class: WorktreeMergeClass, is_refinery: bool) -> ManagedWorktreeInfo {
		ManagedWorktreeInfo {
			path: PathBuf::from("/tmp/wt"),
			branch: "loop/task-1".to_string(),
			head_sha: "abc123".to_string(),
			is_refinery,
			dirty: false,
			merge_class,
		}
	}

	#[test]
	fn classification_failure_fails_closed_as_unknown_and_actionable() {
		let failed = Err("git branch --merged failed".to_string());
		assert_eq!(
			classify_merge_class(&failed, "loop/task-1"),
			WorktreeMergeClass::Unknown
		);
		assert!(worktree_is_actionable(&info(
			WorktreeMergeClass::Unknown,
			false
		)));
		assert!(!worktree_is_actionable(&info(
			WorktreeMergeClass::Unknown,
			true
		)));
	}

	#[test]
	fn merged_branches_are_not_actionable_but_candidates_are() {
		let merged = Ok(BTreeSet::from(["loop/task-1".to_string()]));
		assert_eq!(
			classify_merge_class(&merged, "loop/task-1"),
			WorktreeMergeClass::Merged
		);
		assert_eq!(
			classify_merge_class(&merged, "loop/task-2"),
			WorktreeMergeClass::Candidate
		);
		assert_eq!(
			classify_merge_class(&merged, ""),
			WorktreeMergeClass::Unknown
		);
		assert!(!worktree_is_actionable(&info(
			WorktreeMergeClass::Merged,
			false
		)));
		assert!(worktree_is_actionable(&info(
			WorktreeMergeClass::Candidate,
			false
		)));
	}
}
