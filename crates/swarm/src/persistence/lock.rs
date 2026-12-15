//! Per-repository advisory file lock, held for the lifetime of the process.

use refinery_base::Error;
use refinery_base::error::Context as _;
use std::{
	fs::{self, File, OpenOptions},
	path::Path,
};

pub(super) const LOCK_FILE_NAME: &str = "convoys.lock";

pub(super) struct RepoLock {
	file: File,
}

impl Drop for RepoLock {
	fn drop(&mut self) {
		let _ = self.file.unlock();
	}
}

pub(super) fn acquire_repo_lock(path: &Path) -> Result<RepoLock, Error> {
	if let Some(parent) = path.parent() {
		fs::create_dir_all(parent).map_err(|e| {
			format!(
				"cannot create convoy state directory `{}`: {e}",
				parent.display()
			)
		})?;
	}
	let file = OpenOptions::new()
		.read(true)
		.write(true)
		.create(true)
		.truncate(false)
		.open(path)
		.context(format!("cannot open repo lock `{}`", path.display()))?;
	match file.try_lock() {
		Ok(()) => Ok(RepoLock { file }),
		Err(std::fs::TryLockError::WouldBlock) => Err(format!(
			"another refinery harness process holds the repo lock `{}`. Close that process before starting another one; remove the lock only after confirming no harness is running.",
			path.display()
		).into()),
		Err(e) => Err(format!("cannot lock `{}`: {e}", path.display()).into()),
	}
}
