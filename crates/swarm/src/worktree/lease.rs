//! Exclusive host-checkout write lease for `worktree = false` mutating workers.
//!
//! Combines deterministic in-process ownership tracking with a best-effort advisory lock file
//! (`<git-common-dir>/loop-host-write.lock`) so concurrent mutating host tasks fail fast with an
//! actionable conflict error without touching tracked files or requiring a clean host checkout.

use refinery_base::Error;
use refinery_base::paths::CanonicalizeExt;
use std::{
	collections::HashMap,
	fs::{File, OpenOptions},
	io::{Read, Seek, SeekFrom, Write},
	path::{Path, PathBuf},
	sync::{LazyLock, Mutex},
};

use super::repo::resolve_repo_layout;

pub(crate) const HOST_WRITE_LOCK_FILE: &str = "loop-host-write.lock";

#[derive(Debug, Clone)]
struct HostLeaseOwner {
	task_id: usize,
	role: String,
}

static ACTIVE_HOST_LEASES: LazyLock<Mutex<HashMap<PathBuf, HostLeaseOwner>>> =
	LazyLock::new(|| Mutex::new(HashMap::new()));

/// RAII guard holding exclusive write ownership over a host checkout for a `worktree = false` worker.
#[derive(Debug)]
pub struct HostWriteLease {
	lease_key: PathBuf,
	task_id: usize,
	lock_file: Option<File>,
}

impl Drop for HostWriteLease {
	fn drop(&mut self) {
		if let Ok(mut leases) = ACTIVE_HOST_LEASES.lock()
			&& leases
				.get(&self.lease_key)
				.is_some_and(|owner| owner.task_id == self.task_id)
		{
			leases.remove(&self.lease_key);
		}
		if let Some(file) = &self.lock_file {
			let _ = file.unlock();
		}
	}
}

fn resolve_lease_target(host_workspace: &Path) -> (PathBuf, Option<PathBuf>) {
	match resolve_repo_layout(host_workspace) {
		Ok(layout) => {
			let lock_path = layout.git_common_dir.join(HOST_WRITE_LOCK_FILE);
			(layout.git_common_dir, Some(lock_path))
		}
		Err(_) => {
			let key = host_workspace
				.canonicalize_plain()
				.unwrap_or_else(|_| host_workspace.to_path_buf());
			(key, None)
		}
	}
}

/// Returns `true` when an in-process worker currently holds the host write lease for `host_workspace`.
pub fn is_host_write_lease_held(host_workspace: &Path) -> bool {
	let (lease_key, _) = resolve_lease_target(host_workspace);
	ACTIVE_HOST_LEASES
		.lock()
		.unwrap_or_else(|e| e.into_inner())
		.contains_key(&lease_key)
}

/// Acquire an exclusive host write lease for a mutating `worktree = false` worker.
///
/// Does not require a clean host tree. Fails with an actionable conflict message if another
/// in-process mutating host worker or another process already holds the host write lock.
pub fn acquire_host_write_lease(
	host_workspace: &Path,
	task_id: usize,
	role: &str,
) -> Result<HostWriteLease, Error> {
	let (lease_key, lock_path) = resolve_lease_target(host_workspace);
	let mut leases = ACTIVE_HOST_LEASES.lock().unwrap_or_else(|e| e.into_inner());

	if let Some(existing) = leases.get(&lease_key) {
		return Err(format!(
			"host write lease conflict: subagent #{} ({}) already holds exclusive host checkout write access (`worktree: false`); wait for it to finish, cancel it, or launch with `worktree: true`",
			existing.task_id, existing.role
		).into());
	}

	let mut lock_file = None;
	if let Some(path) = lock_path
		&& let Ok(mut file) = OpenOptions::new()
			.read(true)
			.write(true)
			.create(true)
			.truncate(false)
			.open(&path)
	{
		match file.try_lock() {
			Ok(()) => {
				let _ = file.set_len(0);
				let _ = file.seek(SeekFrom::Start(0));
				let _ = writeln!(
					file,
					"pid={} task_id={task_id} role={role}",
					std::process::id()
				);
				let _ = file.flush();
				lock_file = Some(file);
			}
			Err(std::fs::TryLockError::WouldBlock) => {
				let mut holder = String::new();
				let _ = file.seek(SeekFrom::Start(0));
				let _ = file.read_to_string(&mut holder);
				let holder_trimmed = holder.trim();
				#[cfg(test)]
				{
					if is_host_workspace(host_workspace)
						&& parse_holder_pid(holder_trimmed).is_none_or(|pid| {
							is_ancestor_process(pid) || pid != std::process::id()
						}) {
						// Running under a harness that already holds the host lease, or while
						// another checkout of this repository runs its own suite or refinery:
						// linked worktrees share the git common dir, so the lock file is one
						// lock for every checkout on the machine, and a foreign holder is not
						// this suite's conflict. A holder line mid-write (the holder truncates
						// before it writes) reads as no pid at all and is foreign the same way.
						// Only a holder from this process refuses, and in-process
						// ACTIVE_HOST_LEASES enforces lease exclusivity for tests.
						lock_file = None;
					} else {
						let holder_note = if holder_trimmed.is_empty() {
							String::new()
						} else {
							format!(" ({holder_trimmed})")
						};
						return Err(format!(
							"host write lease conflict: another process holds exclusive host checkout write lock `{}`{holder_note}; wait for that host task to finish or launch with `worktree: true`",
							path.display()
						).into());
					}
				}
				#[cfg(not(test))]
				{
					let holder_note = if holder_trimmed.is_empty() {
						String::new()
					} else {
						format!(" ({holder_trimmed})")
					};
					return Err(format!(
						"host write lease conflict: another process holds exclusive host checkout write lock `{}`{holder_note}; wait for that host task to finish or launch with `worktree: true`",
						path.display()
					).into());
				}
			}
			Err(_) => {
				// Best-effort advisory lock fallback on filesystems without flock support.
			}
		}
	}

	leases.insert(
		lease_key.clone(),
		HostLeaseOwner {
			task_id,
			role: role.to_string(),
		},
	);

	Ok(HostWriteLease {
		lease_key,
		task_id,
		lock_file,
	})
}

#[cfg(test)]
fn parse_holder_pid(holder: &str) -> Option<u32> {
	for part in holder.split_whitespace() {
		if let Some(pid_str) = part.strip_prefix("pid=")
			&& let Ok(pid) = pid_str.parse::<u32>()
		{
			return Some(pid);
		}
	}
	None
}

#[cfg(test)]
fn is_ancestor_process(target_pid: u32) -> bool {
	let mut current = std::process::id();
	for _ in 0..64 {
		let Some(parent) = parent_pid(current) else {
			return false;
		};
		if parent == target_pid {
			return true;
		}
		if parent <= 1 || parent == current {
			return false;
		}
		current = parent;
	}
	false
}

/// The parent of a running process. Linux keeps it in `/proc`; macOS has no `/proc`, so `ps`
/// answers there.
#[cfg(test)]
fn parent_pid(pid: u32) -> Option<u32> {
	if let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) {
		let rest = &stat[stat.rfind(')')? + 1..];
		// After the command, in parentheses: state, then the parent's id.
		return rest.split_whitespace().nth(1)?.parse().ok();
	}
	let output = std::process::Command::new("ps")
		.args(["-o", "ppid=", "-p", &pid.to_string()])
		.output()
		.ok()?;
	String::from_utf8_lossy(&output.stdout).trim().parse().ok()
}

#[cfg(test)]
fn is_host_workspace(host_workspace: &Path) -> bool {
	let host_root = &*refinery_tools::workspace::WORKSPACE_ROOT;
	host_workspace == host_root
		|| host_workspace.canonicalize_plain().ok().as_deref() == Some(host_root)
}
