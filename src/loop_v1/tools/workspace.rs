//! Workspace path sandboxing, glob compilation, and build verification tracking.
//!
//! Submodules:
//! - [`anchors`]: Zero-allocation `LineHash`, `LineAnchor`, drift relocation, and line splitting.
//! - [`context`]: Task-local `SwarmTaskContext`, swarm scopes, and interactive session attribution.
//! - [`target_dir`]: Effective Cargo target directory resolution and per-target async build locks.
//! - [`verify`]: Typed verification state machine recording check/test evidence per task.
//! - [`resolve`]: Path sandboxing, task-scope read/write enforcement, and secret-path policy.
//! - [`io`]: Bounded reads, atomic writes, binary sniffing, and anchored line reads.
//! - [`glob`]: Compiled file glob matching for workspace file filters.

mod anchors;
mod context;
mod glob;
mod io;
mod resolve;
mod target_dir;
mod verify;

pub(crate) use anchors::*;

#[cfg(test)]
pub(crate) use context::with_interactive_session;
pub(crate) use context::{
	SwarmTaskContext, active_task_scope, current_interactive_session, current_task_context,
	with_optional_interactive_session, with_optional_interactive_session_sync,
	with_task_workspace,
};
pub(crate) use glob::GlobMatcher;
pub(crate) use io::{
	MAX_TOOL_FILE_BYTES, atomic_write_file, has_nul_byte, read_bounded_bytes,
	read_bounded_utf8, read_workspace_anchored_line,
};
pub(crate) use resolve::{
	display_relative, ensure_not_workspace_root, ensure_workspace_read_allowed,
	ensure_workspace_write_allowed, is_secret_path, resolve_workspace_path,
	resolve_workspace_write_path,
};
#[cfg(test)]
pub(crate) use target_dir::cargo_lock_for_target_dir;
pub(crate) use target_dir::{
	active_cargo_lock, effective_cargo_target_dir, shared_host_target_dir,
};
pub(crate) use verify::{
	VerificationTracker, WorkerVerificationEvidence, WorkerVerificationState,
};

use context::TASK_WORKSPACE_CTX;
#[cfg(test)]
use io::ATOMIC_TMP_COUNTER;
#[cfg(test)]
use std::fs;
#[cfg(test)]
use std::sync::atomic::Ordering;

use std::{
	env,
	path::PathBuf,
	sync::{Arc, LazyLock},
};

use crate::loop_v1::paths::CanonicalizeExt;
use crate::loop_v1::session::current_session_workspace;
pub(crate) use crate::loop_v1::swarm::worktree::TaskScope;

/// Directory names skipped by default in recursive directory listings, checkpoints, and `grep`.
pub(crate) const IGNORED_DIRS: &[&str] = &[
	".git",
	"target",
	"node_modules",
	".direnv",
	".cargo",
	".venv",
	"venv",
	"__pycache__",
	".pytest_cache",
	".mypy_cache",
	".ruff_cache",
	".next",
	".nuxt",
	".turbo",
	".svelte-kit",
	".parcel-cache",
	".cache",
	"dist",
	".loop",
	".loop-worktrees",
	".terraform",
	"coverage",
];

/// 64-bit FNV-1a checksum (stable, std-only, good enough for fingerprints/revisions).
///
/// Optimistic-concurrency identity only — not cryptographic security.
#[inline]
pub(crate) fn fnv1a64(bytes: &[u8]) -> u64 {
	let mut h: u64 = 0xcbf2_9ce4_8422_2325;
	for &b in bytes {
		h ^= u64::from(b);
		h = h.wrapping_mul(0x0000_0100_0000_01b3);
	}
	h
}

/// Fixed-width (16 lowercase hex digits) per-file revision from full content bytes.
///
/// Callers must hash the *already-read* full bounded content; no extra disk reads or Git.
pub(crate) fn content_revision(content: &str) -> String {
	format!("{:016x}", fnv1a64(content.as_bytes()))
}

/// Canonical root directory of the active workspace, captured on first tool access.
pub(crate) static WORKSPACE_ROOT: LazyLock<PathBuf> = LazyLock::new(|| {
	env::current_dir()
		.and_then(|p| p.canonicalize_plain())
		.expect("failed to resolve canonical workspace root")
});

/// Global tracker recording modified Rust/Cargo files awaiting `cargo_check` + `cargo_test`.
pub(crate) static WORKSPACE_VERIFY: LazyLock<Arc<VerificationTracker>> =
	LazyLock::new(|| Arc::new(VerificationTracker::new()));

/// Active canonical workspace root for the calling task (isolated worktree if scoped, else [`WORKSPACE_ROOT`]).
#[inline]
pub(crate) fn workspace_root() -> PathBuf {
	TASK_WORKSPACE_CTX
		.try_with(|ctx| ctx.root.clone())
		.unwrap_or_else(|_| {
			current_session_workspace()
				.map(|ctx| ctx.root)
				.unwrap_or_else(|| WORKSPACE_ROOT.clone())
		})
}

/// Returns `true` when the calling task is executing inside an isolated worktree distinct from [`WORKSPACE_ROOT`].
#[inline]
pub(crate) fn is_isolated_worktree() -> bool {
	TASK_WORKSPACE_CTX
		.try_with(|ctx| ctx.root != *WORKSPACE_ROOT)
		.unwrap_or(false)
}

/// Active [`VerificationTracker`] for the calling task (per-worktree tracker if isolated, else [`WORKSPACE_VERIFY`]).
#[inline]
pub(crate) fn active_verify_tracker() -> Arc<VerificationTracker> {
	TASK_WORKSPACE_CTX
		.try_with(|ctx| ctx.verify.clone())
		.unwrap_or_else(|_| {
			current_session_workspace()
				.map(|ctx| ctx.verify)
				.unwrap_or_else(|| WORKSPACE_VERIFY.clone())
		})
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn content_revision_is_fixed_width_stable_and_content_sensitive() {
		assert_eq!(fnv1a64(b""), 0xcbf2_9ce4_8422_2325);
		let a = content_revision("hello\nworld\n");
		assert_eq!(a.len(), 16);
		assert!(
			a.bytes()
				.all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
		);
		assert_eq!(a, content_revision("hello\nworld\n"));
		assert_ne!(a, content_revision("hello\nworld!"));
		assert_ne!(a, content_revision(""));
	}

	#[tokio::test]
	async fn task_local_workspace_isolates_root_and_verification_state() {
		let tmp = env::temp_dir().join(format!(
			"loop_task_local_ws_{}_{}",
			std::process::id(),
			ATOMIC_TMP_COUNTER.fetch_add(1, Ordering::Relaxed)
		));
		fs::create_dir_all(tmp.join("src")).unwrap();
		fs::write(tmp.join("src/lib.rs"), "pub fn isolated() {}\n").unwrap();

		let ctx = SwarmTaskContext::new_root(1, 4).with_worktree(tmp.clone());
		with_task_workspace(ctx, async {
			assert!(is_isolated_worktree());
			let resolved = resolve_workspace_path("src/lib.rs").unwrap();
			assert!(resolved.starts_with(tmp.canonicalize_plain().unwrap()));
			// Escaping back to the host workspace root from an isolated worktree is denied!
			let host_file = WORKSPACE_ROOT.join("Cargo.toml");
			assert!(resolve_workspace_path(host_file.to_str().unwrap()).is_err());

			active_verify_tracker().record_mutation("src/lib.rs");
			assert_eq!(active_verify_tracker().unverified_count(), 1);
		})
		.await;

		assert!(!is_isolated_worktree());
		let _ = fs::remove_dir_all(&tmp);
	}
}
