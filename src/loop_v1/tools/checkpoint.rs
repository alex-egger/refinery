//! Bounded, symlink-safe, mtime-cached workspace session checkpointing, instant rollback, and undo.
//!
//! Submodules:
//! - [`manager`]: The `CheckpointManager` impl: save, restore, list, diff, provenance, and the blob cache.
//! - [`collect`]: Workspace file crawling and bounded added-file collection.
//! - [`tool`]: `CheckpointWorkspace` arguments, schema, and action dispatch.

mod collect;
mod manager;
mod tool;

pub use tool::CheckpointWorkspace;

use std::{
	collections::HashMap,
	path::PathBuf,
	sync::{Arc, LazyLock, Mutex},
	time::SystemTime,
};

use crate::loop_v1::build_info::SourceRevision;

/// Maximum size (2 MiB) of a single file captured in a workspace checkpoint.
pub(crate) const MAX_CHECKPOINT_FILE_BYTES: u64 = 2 * 1024 * 1024;

/// Maximum cumulative bytes (64 MiB) captured in a single full-workspace checkpoint.
const MAX_CHECKPOINT_TOTAL_BYTES: usize = 64 * 1024 * 1024;

/// Maximum number of files captured in a single full-workspace crawl.
const MAX_CHECKPOINT_FILES: usize = 10_000;

/// Maximum number of checkpoints retained in memory (ring-buffered).
const MAX_SAVED_CHECKPOINTS: usize = 16;

/// Maximum number of newly added files surfaced by a checkpoint diff.
pub(crate) const MAX_CHECKPOINT_ADDED_FILES: usize = 32;

/// Maximum entries retained in the stat-keyed `Arc<[u8]>` deduplication cache.
const MAX_FILE_CACHE_ENTRIES: usize = 16_384;

/// File snapshot map: `rel_path -> Some(shared_bytes)` or `None` (tracked as non-existent).
pub type CheckpointFilesMap = HashMap<String, Option<Arc<[u8]>>>;

#[derive(Clone)]
struct CachedBlob {
	len: u64,
	modified: Option<SystemTime>,
	bytes: Arc<[u8]>,
}

/// A snapshot of workspace files at a point in time.
#[derive(Debug, Clone)]
pub struct WorkspaceCheckpoint {
	pub name: String,
	pub root: PathBuf,
	pub files: CheckpointFilesMap,
	pub total_bytes: usize,
	/// Exact package build-input identity captured with the bytes, when complete and knowable.
	/// `None` is required for legacy, scoped, capped, or otherwise incomplete build-input sets.
	pub source_revision: Option<SourceRevision>,
	pub skipped_files: usize,
	pub note: Option<String>,
	/// `true` when every eligible text file in the workspace fit within snapshot limits.
	pub is_full: bool,
}

/// Checkpoint source identity and its comparison with a freshly computed current revision.
#[derive(Debug, Clone)]
pub(crate) struct CheckpointProvenance {
	pub source_revision: Option<SourceRevision>,
	pub current_matches: Option<bool>,
}

impl CheckpointProvenance {
	pub(crate) fn suffix(&self) -> String {
		let (revision, inputs) = self.source_revision.as_ref().map_or_else(
			|| ("unknown".to_string(), "unknown".to_string()),
			|revision| {
				(
					revision.fingerprint.clone(),
					revision.input_count.to_string(),
				)
			},
		);
		let current = self
			.current_matches
			.map_or_else(|| "unknown".to_string(), |matches| matches.to_string());
		format!("source_rev={revision} source_inputs={inputs} current_match={current}")
	}
}

#[derive(Debug, Clone)]
pub(crate) struct CheckpointListEntry {
	pub name: String,
	pub file_count: usize,
	pub note: Option<String>,
	pub provenance: CheckpointProvenance,
}

/// Bounded set of eligible files created after a checkpoint was captured.
#[derive(Debug, Default)]
pub(crate) struct AddedFilesSince {
	pub paths: Vec<String>,
	pub omitted: usize,
	pub scan_capped: bool,
}

impl AddedFilesSince {
	/// Marker appended to checkpoint diff output when the added-file list was capped.
	pub(crate) fn omission_note(&self) -> String {
		if self.omitted == 0 && !self.scan_capped {
			return String::new();
		}
		format!(
			"[+{} added file(s) omitted; checkpoint diff bounded]",
			self.omitted + usize::from(self.scan_capped)
		)
	}
}

pub struct CheckpointManager {
	checkpoints: Mutex<Vec<WorkspaceCheckpoint>>,
	file_cache: Mutex<HashMap<String, CachedBlob>>,
	auto_counter: Mutex<usize>,
}

pub static CHECKPOINT_MGR: LazyLock<CheckpointManager> = LazyLock::new(CheckpointManager::new);
