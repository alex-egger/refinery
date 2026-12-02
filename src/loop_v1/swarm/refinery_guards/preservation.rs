//! Refinery tip preservation: never reset away an unlanded `loop/refinery` commit.
//!
//! Stale tips belonging to a *journalled* batch may be reset only after a durable backup ref is
//! created under `refs/loop/refinery-backups/` and both host and Refinery worktrees are validated
//! clean. Unknown (legacy, unjournalled) unlanded tips remain a hard refusal.

use std::{
	path::PathBuf,
	sync::atomic::{AtomicU64, Ordering},
	time::{SystemTime, UNIX_EPOCH},
};

use crate::Result as CoreResult;
use crate::loop_v1::swarm::worktree::{
	REFINERY_BRANCH, RepoLayout, host_tree_status, run_git,
};

const BACKUP_REF_PREFIX: &str = "refs/loop/refinery-backups/";
const REFINERY_WORKTREE_DIR: &str = "_refinery";
static BACKUP_COUNTER: AtomicU64 = AtomicU64::new(1);

/// Never reset away a Refinery tip which has not landed in the host HEAD.
pub(in crate::loop_v1::swarm) fn ensure_refinery_branch_is_landable(
	layout: &RepoLayout,
	initial_head: &str,
) -> CoreResult<()> {
	let Ok(tip) = run_git(
		&layout.git_root,
		&["rev-parse", "--verify", "refs/heads/loop/refinery"],
	) else {
		return Ok(());
	};
	let tip = tip.trim();
	if tip == initial_head
		|| run_git(
			&layout.git_root,
			&["merge-base", "--is-ancestor", tip, "HEAD"],
		)
		.is_ok()
	{
		return Ok(());
	}
	Err(
		"Unlanded loop/refinery commits exist; merge that branch into HEAD before retrying."
			.into(),
	)
}

/// Current `loop/refinery` tip, or `None` when the branch does not exist yet.
pub(in crate::loop_v1::swarm) fn refinery_tip(
	layout: &RepoLayout,
) -> Result<Option<String>, String> {
	match run_git(
		&layout.git_root,
		&[
			"show-ref",
			"--verify",
			"--hash",
			&format!("refs/heads/{REFINERY_BRANCH}"),
		],
	) {
		Ok(tip) => Ok(Some(tip.trim().to_string())),
		Err(_) => Ok(None),
	}
}

/// Read-only validation of the dedicated Refinery worktree before any reset/backup.
pub(in crate::loop_v1::swarm) fn ensure_refinery_worktree_clean(
	layout: &RepoLayout,
) -> Result<(), String> {
	let wt = layout.worktrees_base.join(REFINERY_WORKTREE_DIR);
	if !wt.exists() {
		return Ok(());
	}
	if !wt.join(".git").exists() {
		return Err(format!(
			"refusing to reset Refinery tip: unexpected directory at {} (not a Git worktree)",
			wt.display()
		));
	}
	let status = host_tree_status(&wt).map_err(|e| {
		format!(
			"cannot validate Refinery worktree {} before reset: {e}",
			wt.display()
		)
	})?;
	if !status.trim().is_empty() {
		return Err(format!(
			"refusing to reset Refinery tip: worktree {} is dirty (preserved): {}",
			wt.display(),
			status.lines().take(4).collect::<Vec<_>>().join("; ")
		));
	}
	let branch =
		run_git(&wt, &["symbolic-ref", "--quiet", "--short", "HEAD"]).unwrap_or_default();
	if branch.trim() != REFINERY_BRANCH {
		return Err(format!(
			"refusing to reset Refinery tip: worktree {} is on unexpected branch `{branch}`",
			wt.display()
		));
	}
	Ok(())
}

/// Create and verify a durable backup ref for the current Refinery tip.
///
/// Returns `None` when no Refinery branch exists (there is nothing to preserve).
pub(in crate::loop_v1::swarm) fn backup_refinery_tip(
	layout: &RepoLayout,
	phase_tag: &str,
) -> Result<Option<String>, String> {
	let Some(tip) = refinery_tip(layout)? else {
		return Ok(None);
	};
	let now = SystemTime::now()
		.duration_since(UNIX_EPOCH)
		.map(|d| d.as_secs())
		.unwrap_or_default();
	let unique = BACKUP_COUNTER.fetch_add(1, Ordering::Relaxed);
	let backup_ref = format!(
		"{BACKUP_REF_PREFIX}{phase_tag}-{now}-{}-{unique}",
		std::process::id()
	);
	run_git(&layout.git_root, &["update-ref", &backup_ref, &tip])?;
	let verified = run_git(
		&layout.git_root,
		&["rev-parse", "--verify", &format!("{backup_ref}^{{commit}}")],
	)
	.map_err(|e| format!("backup ref `{backup_ref}` was not created durably: {e}"))?;
	if verified.trim() != tip {
		return Err(format!(
			"backup ref `{backup_ref}` points to `{verified}` instead of preserved tip `{tip}`"
		));
	}
	Ok(Some(backup_ref))
}

/// Reset the Refinery branch to `target` after the caller has backed it up and validated state.
pub(in crate::loop_v1::swarm) fn reset_refinery_tip(
	layout: &RepoLayout,
	target: &str,
) -> Result<(), String> {
	let wt = layout.worktrees_base.join(REFINERY_WORKTREE_DIR);
	if wt.join(".git").exists() {
		// Moving a checked-out branch with `update-ref` would leave the worktree index dirty;
		// checkout -B resets the branch and its worktree together.
		run_git(&wt, &["checkout", "-B", REFINERY_BRANCH, target]).map_err(|e| {
			format!("failed to reset Refinery worktree to `{target}` after backup: {e}")
		})?;
	} else {
		run_git(
			&layout.git_root,
			&[
				"update-ref",
				&format!("refs/heads/{REFINERY_BRANCH}"),
				target,
			],
		)
		.map_err(|e| {
			format!("failed to reset Refinery branch to `{target}` after backup: {e}")
		})?;
	}
	Ok(())
}

/// List backup refs, newest first (used by recovery summaries and crash tests).
#[allow(dead_code)]
pub(in crate::loop_v1::swarm) fn list_backup_refs(
	layout: &RepoLayout,
) -> Result<Vec<(String, String)>, String> {
	let raw = run_git(
		&layout.git_root,
		&[
			"for-each-ref",
			"--format=%(refname) %(objectname)",
			BACKUP_REF_PREFIX,
		],
	)?;
	Ok(raw
		.lines()
		.filter_map(|line| {
			let (name, sha) = line.trim().split_once(' ')?;
			Some((name.to_string(), sha.to_string()))
		})
		.collect())
}

/// Absolute path of the dedicated Refinery worktree (managed by the worktree module).
#[allow(dead_code)]
pub(in crate::loop_v1::swarm) fn refinery_worktree_path(layout: &RepoLayout) -> PathBuf {
	layout.worktrees_base.join(REFINERY_WORKTREE_DIR)
}
