//! Synchronous Git subprocess execution and the worktree admin lock.

use std::{
	process::{Command, Stdio},
	sync::{LazyLock, Mutex},
};

/// Process-wide lock protecting `.git/worktrees` and branch ref mutations across concurrent tasks.
pub(super) static GIT_ADMIN_LOCK: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));

/// Run a synchronous `git` command in `cwd` and return trimmed stdout on `0` exit status.
pub(crate) fn run_git(cwd: &std::path::Path, args: &[&str]) -> Result<String, String> {
	let out = Command::new("git")
		.args(args)
		.current_dir(cwd)
		.stdin(Stdio::null())
		.stdout(Stdio::piped())
		.stderr(Stdio::piped())
		.output()
		.map_err(|e| format!("failed to execute `git {}`: {e}", args.join(" ")))?;

	if !out.status.success() {
		let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
		let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
		let detail = if !stderr.is_empty() { stderr } else { stdout };
		return Err(format!("`git {}` failed: {detail}", args.join(" ")));
	}

	Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}
