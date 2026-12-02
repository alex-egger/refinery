//! Git merge and auto-format commit helpers used during Refinery integration.

use std::path::Path;

use crate::loop_v1::swarm::worktree::run_git;

pub(super) fn try_git_merge_branch(
	refinery_git_root: &Path,
	branch: &str,
) -> Result<(), String> {
	let msg = format!("loop(refinery): integrate {branch}");
	match run_git(
		refinery_git_root,
		&[
			"-c",
			"user.name=loop-refinery",
			"-c",
			"user.email=refinery@loop-engineering.local",
			"merge",
			"--no-gpg-sign",
			"--no-edit",
			"-m",
			&msg,
			branch,
		],
	) {
		Ok(_) => Ok(()),
		Err(err) => {
			let _ = run_git(refinery_git_root, &["merge", "--abort"]);
			Err(format!("Git merge conflict integrating `{branch}`:\n{err}"))
		}
	}
}

/// Commit any auto-fmt tweaks produced during verification.
pub(super) fn commit_auto_fmt_changes(refinery_git_root: &Path) -> Result<(), String> {
	let status = run_git(refinery_git_root, &["status", "--porcelain"])?;
	if !status.trim().is_empty() {
		run_git(refinery_git_root, &["add", "-A"])?;
		run_git(
			refinery_git_root,
			&[
				"-c",
				"user.name=loop-refinery",
				"-c",
				"user.email=refinery@loop-engineering.local",
				"commit",
				"--no-gpg-sign",
				"-m",
				"loop(refinery): cargo fmt",
			],
		)?;
	}
	Ok(())
}
