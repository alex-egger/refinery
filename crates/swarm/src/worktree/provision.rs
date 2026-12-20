//! Provisioning of isolated task worktrees and the dedicated Refinery worktree.

use refinery_base::Error;
use refinery_base::error::Context as _;
use refinery_base::paths::CanonicalizeExt;
use std::{
	fs,
	path::{Path, PathBuf},
};

use super::{
	RepoLayout,
	git::{GIT_ADMIN_LOCK, run_git},
	naming::{REFINERY_BRANCH, launch_instance_id, sanitize_slug},
	repo::{REFINERY_DIR_NAME, ensure_git_exclude, resolve_repo_layout},
	status::{head_commit_sha, summarize_status, worktree_status},
	types::TaskWorktree,
};

/// Create a fresh isolated Git worktree on branch `loop/task-<slug>` starting at the host's `HEAD`.
pub fn create_task_worktree(
	host_workspace: &Path,
	raw_slug: &str,
) -> Result<TaskWorktree, Error> {
	let layout = resolve_repo_layout(host_workspace)?;
	let _guard = GIT_ADMIN_LOCK.lock().unwrap_or_else(|e| e.into_inner());

	ensure_git_exclude(&layout);
	fs::create_dir_all(&layout.worktrees_base).context(format!(
		"failed to create {}",
		layout.worktrees_base.display()
	))?;

	let slug = sanitize_slug(raw_slug);
	let branch = format!("loop/task-{slug}-{}", launch_instance_id());
	let wt_git_root = layout
		.worktrees_base
		.join(format!("task-{slug}-{}", launch_instance_id()));

	let existing_branch = format!("refs/heads/{branch}");
	if run_git(
		&layout.git_root,
		&["rev-parse", "--verify", &existing_branch],
	)
	.is_ok()
	{
		return Err(format!("refusing to reset existing worker branch `{branch}`").into());
	}
	if wt_git_root.exists() {
		return Err(format!(
			"refusing to remove existing worker path {}",
			wt_git_root.display()
		)
		.into());
	}
	let _ = run_git(&layout.git_root, &["worktree", "prune"]);

	let base_commit = head_commit_sha(&layout.git_root)?;
	let wt_str = wt_git_root.to_string_lossy().into_owned();
	run_git(
		&layout.git_root,
		&[
			"worktree",
			"add",
			"--force",
			"-B",
			&branch,
			&wt_str,
			&base_commit,
		],
	)?;

	let wt_git_root = wt_git_root.canonicalize_plain().unwrap_or(wt_git_root);
	let wt_crate_root = if layout.crate_rel_path.as_os_str().is_empty() {
		wt_git_root.clone()
	} else {
		wt_git_root.join(&layout.crate_rel_path)
	};

	Ok(TaskWorktree {
		slug,
		branch,
		worktree_git_root: wt_git_root,
		worktree_crate_root: wt_crate_root,
		base_commit,
	})
}

/// Ensure the dedicated `.loop-worktrees/_refinery` Git worktree exists and is reset cleanly to `target_sha`.
///
/// Fail closed before any checkout or ref mutation: an unexpected directory at the managed path
/// or a dirty worktree is preserved and reported as an error. Clean worktrees are moved to the
/// target with `checkout -B`; no reset, clean, or recursive delete is ever performed.
pub fn prepare_refinery_worktree(
	layout: &RepoLayout,
	target_sha: &str,
) -> Result<(PathBuf, PathBuf), Error> {
	let _guard = GIT_ADMIN_LOCK.lock().unwrap_or_else(|e| e.into_inner());

	// Validate the target before touching worktrees or refs.
	let target = run_git(
		&layout.git_root,
		&["rev-parse", "--verify", &format!("{target_sha}^{{commit}}")],
	)
	.context(format!("invalid refinery target `{target_sha}`"))?;

	ensure_git_exclude(layout);
	fs::create_dir_all(&layout.worktrees_base).context(format!(
		"failed to create {}",
		layout.worktrees_base.display()
	))?;

	let refinery_git_root = layout.worktrees_base.join(REFINERY_DIR_NAME);
	let wt_str = refinery_git_root.to_string_lossy().into_owned();

	if refinery_git_root.exists() {
		if !refinery_git_root.join(".git").exists() {
			return Err(format!(
				"refusing to remove unexpected directory at {} (not a Git worktree)",
				refinery_git_root.display()
			)
			.into());
		}
		verify_refinery_worktree(&refinery_git_root, layout)?;

		let status = worktree_status(&refinery_git_root).map_err(|e| {
			format!(
				"cannot verify refinery worktree {} before checkout: {e}",
				refinery_git_root.display()
			)
		})?;
		if !status.trim().is_empty() {
			return Err(format!(
				"refusing to reset dirty refinery worktree {} (preserved): {}",
				refinery_git_root.display(),
				summarize_status(&status)
			)
			.into());
		}

		let current_branch = run_git(
			&refinery_git_root,
			&["symbolic-ref", "--quiet", "--short", "HEAD"],
		)
		.unwrap_or_default();
		if current_branch != REFINERY_BRANCH {
			return Err(format!(
				"refusing to reset refinery worktree {} on unexpected branch `{current_branch}`",
				refinery_git_root.display()
			)
			.into());
		}

		run_git(
			&refinery_git_root,
			&["checkout", "-B", REFINERY_BRANCH, &target],
		)
		.map_err(|e| {
			format!("failed to reset clean refinery worktree to `{target_sha}`: {e}")
		})?;
	} else {
		run_git(&layout.git_root, &["worktree", "prune"]).map_err(|e| {
			format!("failed to prune stale worktrees before refinery setup: {e}")
		})?;
		run_git(
			&layout.git_root,
			&["worktree", "add", "-B", REFINERY_BRANCH, &wt_str, &target],
		)
		.context(format!("failed to create refinery worktree at {wt_str}"))?;
	}

	let refinery_git_root = refinery_git_root
		.canonicalize_plain()
		.unwrap_or(refinery_git_root);
	let refinery_crate_root = if layout.crate_rel_path.as_os_str().is_empty() {
		refinery_git_root.clone()
	} else {
		refinery_git_root.join(&layout.crate_rel_path)
	};

	Ok((refinery_git_root, refinery_crate_root))
}

/// Confirm an existing managed path is a Git worktree belonging to this repository.
fn verify_refinery_worktree(path: &Path, layout: &RepoLayout) -> Result<(), Error> {
	let top = run_git(path, &["rev-parse", "--show-toplevel"]).map_err(|e| {
		format!(
			"unexpected directory at {}: not a Git worktree ({e})",
			path.display()
		)
	})?;
	let top_path = PathBuf::from(&top);
	let top_canon = top_path.canonicalize_plain().unwrap_or(top_path);
	let path_canon = path
		.canonicalize_plain()
		.unwrap_or_else(|_| path.to_path_buf());
	if top_canon != path_canon {
		return Err(format!(
			"refusing to reuse worktree at {}: unexpected root `{}`",
			path.display(),
			top
		)
		.into());
	}

	let common = run_git(path, &["rev-parse", "--git-common-dir"]).context(format!(
		"cannot verify refinery worktree {}",
		path.display()
	))?;
	let common_path = PathBuf::from(&common);
	let common_canon = if common_path.is_absolute() {
		common_path.canonicalize_plain().unwrap_or(common_path)
	} else {
		let joined = path.join(&common_path);
		joined.canonicalize_plain().unwrap_or(joined)
	};
	if common_canon != layout.git_common_dir {
		return Err(format!(
			"refusing to reuse worktree at {}: it belongs to a different Git repository",
			path.display()
		)
		.into());
	}
	Ok(())
}
