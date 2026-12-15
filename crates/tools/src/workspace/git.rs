//! Synchronous Git subprocess execution and the worktree admin lock.

use refinery_base::Error;
use refinery_base::error::Context as _;
use std::{
	process::{Command, Stdio},
	sync::{LazyLock, Mutex},
};

/// Process-wide lock protecting `.git/worktrees` and branch ref mutations across concurrent tasks.
pub static GIT_ADMIN_LOCK: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));

/// Run a synchronous `git` command in `cwd` and return trimmed stdout on `0` exit status.
pub fn run_git(cwd: &std::path::Path, args: &[&str]) -> Result<String, Error> {
	let mut git = Command::new("git");
	// git runs hooks and helpers that read its environment, so it is not told this run's keys:
	// it inherits only what [`refinery_base::keys::child_environment`] keeps.
	git.env_clear();
	git.envs(refinery_base::keys::child_environment());
	let out = git
		.args(args)
		.current_dir(cwd)
		.stdin(Stdio::null())
		.stdout(Stdio::piped())
		.stderr(Stdio::piped())
		.output()
		.context(format!("failed to execute `git {}`", args.join(" ")))?;

	if !out.status.success() {
		let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
		let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
		let detail = if !stderr.is_empty() { stderr } else { stdout };
		return Err(format!("`git {}` failed: {detail}", args.join(" ")).into());
	}

	Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}
