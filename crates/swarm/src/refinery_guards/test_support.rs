//! Shared test helpers for the Refinery guard tests.

use std::{
	future::Future,
	path::{Path, PathBuf},
	pin::Pin,
	sync::{Arc, Mutex},
};

use crate::{refinery::RefineryCandidate, worktree::run_git};
use refinery_base::Error;

pub(super) type VerifyCall = (PathBuf, Option<String>);
type VerifyFuture<'a> =
	Pin<Box<dyn Future<Output = std::result::Result<(), Error>> + Send + 'a>>;

pub(super) fn git(repo: &Path, args: &[&str]) -> String {
	run_git(repo, args).expect("git command should succeed")
}

pub(super) fn head_sha(repo: &Path) -> String {
	git(repo, &["rev-parse", "HEAD"])
}

/// Point `loop/refinery` at a fresh commit that is not contained in `HEAD`.
pub(super) fn make_unlanded_refinery_tip(repo: &Path, parent: &str) -> String {
	// `HEAD^{tree}` is git's own revision syntax, not a formatting argument.
	#[allow(clippy::literal_string_with_formatting_args)]
	let tree = git(repo, &["rev-parse", "HEAD^{tree}"]);
	let tip = git(
		repo,
		&[
			"-c",
			"user.name=test",
			"-c",
			"user.email=test@example.com",
			"commit-tree",
			&tree,
			"-p",
			parent,
			"-m",
			"unlanded refinery tip",
		],
	);
	git(repo, &["update-ref", "refs/heads/loop/refinery", &tip]);
	tip
}

pub(super) fn candidate(branch: &str, acceptance_filter: Option<&str>) -> RefineryCandidate {
	RefineryCandidate {
		label: branch.to_string(),
		branch: branch.to_string(),
		worktree_git_root: None,
		acceptance_filter: acceptance_filter.map(str::to_string),
	}
}

/// Records every `(crate_root, filter)` pair and optionally rejects one exact filter.
pub(super) fn recording_verifier(
	calls: Arc<Mutex<Vec<VerifyCall>>>,
	reject_filter: Option<&'static str>,
) -> impl for<'a> Fn(&'a Path, Option<&'a str>) -> VerifyFuture<'a> + Send + Sync {
	move |root: &Path, filter: Option<&str>| -> VerifyFuture<'_> {
		let root = root.to_path_buf();
		let filter = filter.map(str::to_string);
		let calls = Arc::clone(&calls);
		Box::pin(async move {
			calls
				.lock()
				.expect("verify call log lock")
				.push((root, filter.clone()));
			if reject_filter == filter.as_deref() {
				Err(format!("acceptance filter `{filter:?}` failed").into())
			} else {
				Ok(())
			}
		})
	}
}
