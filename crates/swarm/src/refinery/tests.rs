//! Refinery integration tests: bisection, acceptance worktree, fail-closed preflight, host safety.

use super::*;
use crate::worktree::{
	commit_worktree_changes, create_task_worktree, head_commit_sha, host_tree_status,
	list_managed_worktrees, resolve_repo_layout, run_git, tests::init_temp_git_repo,
};
use refinery_base::Error;
use std::{
	fs,
	future::Future,
	path::{Path, PathBuf},
	pin::Pin,
	sync::{Arc, Mutex},
};
type AcceptanceCall = (PathBuf, Option<String>, bool, bool);
type VerifyFuture<'a> = Pin<Box<dyn Future<Output = Result<(), Error>> + Send + 'a>>;

mod acceptance;
mod bisect;
mod fail_closed;
mod host;
mod recovery;

fn candidate_with_file(
	repo_root: &Path,
	crate_dir: &Path,
	slug: &str,
	file: &str,
) -> (RefineryCandidate, String) {
	let wt = create_task_worktree(crate_dir, slug).expect("candidate worktree");
	fs::write(
		wt.worktree_crate_root.join(file),
		"pub const CANDIDATE: bool = true;\n",
	)
	.expect("write candidate change");
	commit_worktree_changes(&wt, &format!("task {slug}")).expect("commit candidate");
	let branch = wt.branch.clone();
	let sha = run_git(repo_root, &["rev-parse", &branch]).expect("candidate commit");
	(
		RefineryCandidate {
			label: slug.to_string(),
			branch,
			worktree_git_root: Some(wt.worktree_git_root),
			acceptance_filter: None,
		},
		sha,
	)
}

fn never_verifier<'a>(_: &'a Path, _: Option<&'a str>) -> VerifyFuture<'a> {
	Box::pin(async { panic!("verification must not run for a dirty host") })
}

fn recording_acceptance_verifier(
	calls: Arc<Mutex<Vec<AcceptanceCall>>>,
	host_change: PathBuf,
) -> impl for<'a> Fn(&'a Path, Option<&'a str>) -> VerifyFuture<'a> + Send + Sync {
	move |root: &Path, filter: Option<&str>| -> VerifyFuture<'_> {
		let root = root.to_path_buf();
		let filter = filter.map(str::to_string);
		let calls = Arc::clone(&calls);
		let host_change = host_change.clone();
		Box::pin(async move {
			let integrated = root.join("accepted.rs").is_file();
			let host_changed_during_verify = host_change.exists();
			calls.lock().expect("call log lock").push((
				root,
				filter,
				integrated,
				host_changed_during_verify,
			));
			Ok(())
		})
	}
}

fn host_mutating_verifier(
	repo_root: PathBuf,
	late_dirty: PathBuf,
	move_head: bool,
) -> impl for<'a> Fn(&'a Path, Option<&'a str>) -> VerifyFuture<'a> + Send + Sync {
	move |_: &Path, filter: Option<&str>| -> VerifyFuture<'_> {
		let repo_root = repo_root.clone();
		let late_dirty = late_dirty.clone();
		let filter = filter.map(str::to_string);
		Box::pin(async move {
			if filter.is_none() {
				if move_head {
					fs::write(
						repo_root.join("host_move.rs"),
						"pub const HOST: bool = true;\n",
					)
					.expect("write host move");
					run_git(&repo_root, &["add", "-A"]).expect("stage host move");
					run_git(
						&repo_root,
						&["commit", "--no-gpg-sign", "-m", "host moved during verify"],
					)
					.expect("commit host move");
				} else {
					fs::write(&late_dirty, "late dirty host file\n")
						.expect("dirty host during verify");
				}
			}
			Ok(())
		})
	}
}
