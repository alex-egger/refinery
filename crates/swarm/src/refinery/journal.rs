//! Versioned, crash-safe Refinery journal and process-scoped OS locking.
//!
//! The journal lives in `<git-common-dir>/loop/refinery.json` (the same durable location used by
//! Convoy persistence) and is replaced atomically at each phase transition. Every write is
//! `fsync`ed before the rename, and the parent directory is synced afterwards, so a crash can
//! only leave a complete previous phase or a complete new phase on disk.
//!
//! The companion `<git-common-dir>/loop/refinery.lock` is an advisory OS file lock held for one
//! batch. A contending Refinery process fails immediately, before it touches a worktree, ref, or
//! the journal.

use std::{
	fs::{self, File, OpenOptions},
	io::Write,
	path::{Path, PathBuf},
	sync::atomic::{AtomicU64, Ordering},
	time::{SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};

use crate::worktree::RepoLayout;

use super::types::{RefineryCandidate, RefineryOutcome};
use refinery_base::Error;
use refinery_base::error::Context as _;

/// Journal schema version. Unknown versions are rejected instead of being interpreted.
pub(super) const JOURNAL_VERSION: u32 = 1;
pub(super) const JOURNAL_DIR_NAME: &str = "loop";
pub(super) const JOURNAL_FILE_NAME: &str = "refinery.json";
pub(super) const LOCK_FILE_NAME: &str = "refinery.lock";

/// Hard ceiling before parsing, so a corrupt journal cannot force an unbounded allocation.
const MAX_JOURNAL_BYTES: u64 = 8 * 1024 * 1024;
static TEMP_COUNTER: AtomicU64 = AtomicU64::new(1);

pub(super) fn journal_path(layout: &RepoLayout) -> PathBuf {
	layout
		.git_common_dir
		.join(JOURNAL_DIR_NAME)
		.join(JOURNAL_FILE_NAME)
}

fn lock_path(layout: &RepoLayout) -> PathBuf {
	layout
		.git_common_dir
		.join(JOURNAL_DIR_NAME)
		.join(LOCK_FILE_NAME)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum JournalPhase {
	/// Recorded before any worktree or ref mutation for a new batch.
	Integrating,
	/// Full-suite verification passed; acceptance and host landing have not completed.
	Verified,
	/// A rejection outcome was persisted and returned to the caller.
	Rejected,
	/// The verified commit landed in the host (or was already there on recovery).
	Landed,
}

impl JournalPhase {
	/// Stable, refname-safe tag used for backup refs.
	pub(super) fn as_str(self) -> &'static str {
		match self {
			Self::Integrating => "integrating",
			Self::Verified => "verified",
			Self::Rejected => "rejected",
			Self::Landed => "landed",
		}
	}
}

/// Complete on-disk state of one Refinery batch.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct JournalEntry {
	pub(super) version: u32,
	/// Host HEAD the batch started from; the safe reset target for interrupted batches.
	pub(super) base_sha: String,
	/// Refinery tip after a complete full-suite verification pass.
	#[serde(default)]
	pub(super) verified_sha: Option<String>,
	/// Candidates requested for this batch.
	pub(super) candidates: Vec<RefineryCandidate>,
	/// Subset that passed the full suite; acceptance/landing must use these, not `candidates`.
	#[serde(default)]
	pub(super) verified_candidates: Vec<RefineryCandidate>,
	pub(super) phase: JournalPhase,
	/// Persisted rejection/landing result, replayed verbatim on recovery.
	#[serde(default)]
	pub(super) outcome: Option<RefineryOutcome>,
	/// `(branch, diagnostics)` for conflicts, bisected failures, and acceptance failures.
	#[serde(default)]
	pub(super) diagnostics: Vec<(String, String)>,
	/// Backup ref created before resetting a stale/unlanded Refinery tip, if any.
	#[serde(default)]
	pub(super) backup_ref: Option<String>,
	pub(super) updated_at_secs: u64,
}

impl JournalEntry {
	pub(super) fn integrating(
		base_sha: String,
		candidates: Vec<RefineryCandidate>,
		backup_ref: Option<String>,
	) -> Self {
		Self {
			version: JOURNAL_VERSION,
			base_sha,
			verified_sha: None,
			candidates,
			verified_candidates: Vec::new(),
			phase: JournalPhase::Integrating,
			outcome: None,
			diagnostics: Vec::new(),
			backup_ref,
			updated_at_secs: unix_now(),
		}
	}

	pub(super) fn with_phase(mut self, phase: JournalPhase) -> Self {
		self.phase = phase;
		self.updated_at_secs = unix_now();
		self
	}
}

pub(super) fn unix_now() -> u64 {
	SystemTime::now()
		.duration_since(UNIX_EPOCH)
		.map(|d| d.as_secs())
		.unwrap_or_default()
}

/// Load and validate a journal. Corrupt or unsupported files are never overwritten.
pub(super) fn load_journal(path: &Path) -> Result<Option<JournalEntry>, Error> {
	let metadata = match fs::symlink_metadata(path) {
		Ok(metadata) => metadata,
		Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
		Err(e) => {
			return Err(
				format!("cannot inspect Refinery journal `{}`: {e}", path.display()).into(),
			);
		}
	};
	if !metadata.file_type().is_file() {
		return Err(format!(
			"Refinery journal `{}` is not a regular file; refusing to overwrite it",
			path.display()
		)
		.into());
	}
	if metadata.len() > MAX_JOURNAL_BYTES {
		return Err(format!(
			"corrupt Refinery journal `{}` is {} bytes (limit {MAX_JOURNAL_BYTES}); it was left untouched",
			path.display(),
			metadata.len()
		).into());
	}
	let bytes = fs::read(path)
		.context(format!("cannot read Refinery journal `{}`", path.display()))?;
	let entry: JournalEntry = serde_json::from_slice(&bytes).map_err(|e| {
		format!(
			"corrupt Refinery journal `{}`: {e}. Move the file aside before retrying; it was left untouched.",
			path.display()
		)
	})?;
	validate_journal(&entry, path)?;
	Ok(Some(entry))
}

fn validate_journal(entry: &JournalEntry, path: &Path) -> Result<(), Error> {
	let corrupt = |reason: &str| {
		format!(
			"corrupt Refinery journal `{}`: {reason}. Move the file aside before retrying; it was left untouched.",
			path.display()
		)
	};
	if entry.version != JOURNAL_VERSION {
		return Err(Error::from(corrupt(&format!(
			"unsupported version {} (expected {JOURNAL_VERSION})",
			entry.version
		))));
	}
	if entry.base_sha.trim().is_empty() {
		return Err(corrupt("empty base HEAD").into());
	}
	if entry.candidates.is_empty()
		|| entry.candidates.iter().any(|c| c.branch.trim().is_empty())
	{
		return Err(corrupt("missing or invalid candidate list").into());
	}
	match entry.phase {
		JournalPhase::Verified | JournalPhase::Landed => {
			if entry
				.verified_sha
				.as_deref()
				.is_none_or(|sha| sha.trim().is_empty())
			{
				return Err(corrupt("verified phase without a verified SHA").into());
			}
		}
		JournalPhase::Rejected | JournalPhase::Integrating => {}
	}
	if matches!(entry.phase, JournalPhase::Landed | JournalPhase::Rejected)
		&& entry.outcome.is_none()
	{
		return Err(corrupt("terminal phase without a persisted outcome").into());
	}
	Ok(())
}

/// Replace the journal atomically via a unique temp file, `fsync`, rename, and parent sync.
pub(super) fn write_journal(path: &Path, entry: &JournalEntry) -> Result<(), Error> {
	let parent = path.parent().ok_or_else(|| {
		format!(
			"Refinery journal `{}` has no parent directory",
			path.display()
		)
	})?;
	fs::create_dir_all(parent).map_err(|e| {
		format!(
			"cannot create Refinery journal directory `{}`: {e}",
			parent.display()
		)
	})?;
	let mut bytes =
		serde_json::to_vec_pretty(entry).context("cannot serialize Refinery journal")?;
	bytes.push(b'\n');

	let name = path
		.file_name()
		.and_then(|n| n.to_str())
		.ok_or_else(|| format!("invalid Refinery journal path `{}`", path.display()))?;
	let unique = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
	let temp = parent.join(format!(".{name}.{}.{}.tmp", std::process::id(), unique));
	let result = (|| -> Result<(), Error> {
		let mut file = OpenOptions::new()
			.write(true)
			.create_new(true)
			.open(&temp)
			.map_err(|e| {
				format!(
					"cannot create temp Refinery journal `{}`: {e}",
					temp.display()
				)
			})?;
		file.write_all(&bytes).map_err(|e| {
			format!(
				"cannot write temp Refinery journal `{}`: {e}",
				temp.display()
			)
		})?;
		file.sync_all().map_err(|e| {
			format!(
				"cannot fsync temp Refinery journal `{}`: {e}",
				temp.display()
			)
		})?;
		drop(file);
		fs::rename(&temp, path).map_err(|e| {
			format!(
				"cannot atomically replace Refinery journal `{}`: {e}",
				path.display()
			)
		})?;
		sync_parent(parent);
		Ok(())
	})();
	if result.is_err() {
		let _ = fs::remove_file(&temp);
	}
	result
}

#[cfg(unix)]
fn sync_parent_unix(parent: &Path) {
	if let Ok(dir) = File::open(parent) {
		let _ = dir.sync_all();
	}
}

#[allow(dead_code)]
fn sync_parent_other(_parent: &Path) {}

#[cfg(not(unix))]
use self::sync_parent_other as sync_parent;
#[cfg(unix)]
use self::sync_parent_unix as sync_parent;

/// Advisory lock held for the lifetime of one Refinery batch.
pub(super) struct RefineryLock {
	file: File,
}

impl Drop for RefineryLock {
	fn drop(&mut self) {
		let _ = self.file.unlock();
	}
}

/// Acquire the per-repository OS lock. A held lock is an immediate, fail-closed error.
pub(super) fn acquire_refinery_lock(layout: &RepoLayout) -> Result<RefineryLock, Error> {
	let path = lock_path(layout);
	if let Some(parent) = path.parent() {
		fs::create_dir_all(parent).map_err(|e| {
			format!(
				"cannot create Refinery state directory `{}`: {e}",
				parent.display()
			)
		})?;
	}
	let file = OpenOptions::new()
		.read(true)
		.write(true)
		.create(true)
		.truncate(false)
		.open(&path)
		.context(format!("cannot open Refinery lock `{}`", path.display()))?;
	match file.try_lock() {
		Ok(()) => Ok(RefineryLock { file }),
		Err(std::fs::TryLockError::WouldBlock) => Err(format!(
			"another Refinery process holds the lock `{}`; wait for that batch to finish before retrying",
			path.display()
		).into()),
		Err(e) => Err(format!("cannot lock `{}`: {e}", path.display()).into()),
	}
}
