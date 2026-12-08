//! Test-only helper for creating isolated temporary Git repositories.

use std::{
	fs,
	path::PathBuf,
	sync::atomic::{AtomicUsize, Ordering},
};

use super::git::run_git;

static TEST_REPO_COUNTER: AtomicUsize = AtomicUsize::new(1);

pub(crate) fn init_temp_git_repo(subcrate: Option<&str>) -> (PathBuf, PathBuf) {
	let id = TEST_REPO_COUNTER.fetch_add(1, Ordering::Relaxed);
	let dir = std::env::temp_dir().join(format!("loop_wt_test_{}_{}", std::process::id(), id));
	let _ = fs::remove_dir_all(&dir);
	fs::create_dir_all(&dir).unwrap();

	run_git(&dir, &["init", "-b", "main"]).unwrap();
	run_git(&dir, &["config", "user.name", "test"]).unwrap();
	run_git(&dir, &["config", "user.email", "test@example.com"]).unwrap();

	let crate_dir = match subcrate {
		Some(rel) => {
			let p = dir.join(rel);
			fs::create_dir_all(&p).unwrap();
			p
		}
		None => dir.clone(),
	};

	fs::write(crate_dir.join("lib.rs"), "pub fn hello() -> usize { 1 }\n").unwrap();
	run_git(&dir, &["add", "-A"]).unwrap();
	run_git(&dir, &["commit", "--no-gpg-sign", "-m", "initial"]).unwrap();
	(dir, crate_dir)
}
