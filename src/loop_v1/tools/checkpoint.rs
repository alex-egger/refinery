//! Bounded, symlink-safe, mtime-cached workspace session checkpointing, instant rollback, and undo.

use std::{
	collections::HashMap,
	fs,
	path::{Path, PathBuf},
	sync::{Arc, LazyLock, Mutex},
	time::SystemTime,
};

use crate::loop_v1::build_info::{
	SourceRevision, compare_source_revisions, source_revision_at,
	source_revision_from_captured,
};
use rig::tool::ToolExecutionError;
use serde::Deserialize;
use serde_json::{Value, json};

#[cfg(test)]
use super::workspace::WORKSPACE_ROOT;
use super::workspace::{
	IGNORED_DIRS, active_task_scope, active_verify_tracker, atomic_write_file,
	display_relative, ensure_workspace_write_allowed, has_nul_byte, is_isolated_worktree,
	is_secret_path, read_bounded_bytes, resolve_workspace_write_path, workspace_root,
};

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
	#[allow(dead_code)]
	pub created_at: SystemTime,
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

impl CheckpointManager {
	pub fn new() -> Self {
		Self {
			checkpoints: Mutex::new(Vec::new()),
			file_cache: Mutex::new(HashMap::new()),
			auto_counter: Mutex::new(1),
		}
	}

	/// Reclaim room in `file_cache` when it has reached [`MAX_FILE_CACHE_ENTRIES`].
	///
	/// Entries whose `Arc<[u8]>` is held only by the cache are cold (no live
	/// `WorkspaceCheckpoint` references them) and are dropped first. If every blob is
	/// still referenced, roughly half of the entries are dropped (least-referenced
	/// first) instead of clearing the whole cache, so hot workspace blobs stay cached
	/// across turns.
	fn evict_if_at_capacity(cache: &mut HashMap<String, CachedBlob>, rel_path: &str) {
		if cache.len() < MAX_FILE_CACHE_ENTRIES || cache.contains_key(rel_path) {
			return;
		}

		let cold: Vec<String> = cache
			.iter()
			.filter(|(_, blob)| Arc::strong_count(&blob.bytes) == 1)
			.map(|(key, _)| key.clone())
			.collect();
		for key in cold {
			cache.remove(&key);
		}

		if cache.len() >= MAX_FILE_CACHE_ENTRIES {
			let mut ranked: Vec<(String, usize)> = cache
				.iter()
				.map(|(key, blob)| (key.clone(), Arc::strong_count(&blob.bytes)))
				.collect();
			ranked.sort_unstable_by_key(|(_, count)| *count);
			let keep = MAX_FILE_CACHE_ENTRIES / 2;
			for (key, _) in ranked.into_iter().skip(keep) {
				cache.remove(&key);
			}
		}
	}

	/// Read or reuse a cached `Arc<[u8]>` when `(len, mtime)` matches the last snapshot,
	/// eliminating redundant disk reads and duplicate heap allocations across turns.
	fn read_cached_blob(
		&self,
		rel_path: &str,
		abs_path: &Path,
		meta: &fs::Metadata,
		allow_binary: bool,
	) -> Option<Arc<[u8]>> {
		let len = meta.len();
		if len > MAX_CHECKPOINT_FILE_BYTES {
			return None;
		}
		let modified = meta.modified().ok();

		let cache_key = if is_isolated_worktree() {
			format!("{}:{rel_path}", workspace_root().display())
		} else {
			rel_path.to_string()
		};
		if let Some(mtime) = modified
			&& let Ok(cache) = self.file_cache.lock()
			&& let Some(hit) = cache.get(&cache_key)
			&& hit.len == len
			&& hit.modified == Some(mtime)
		{
			return Some(Arc::clone(&hit.bytes));
		}

		let vec_bytes = fs::read(abs_path).ok()?;
		if (vec_bytes.len() as u64) > MAX_CHECKPOINT_FILE_BYTES {
			return None;
		}
		if !allow_binary && has_nul_byte(&vec_bytes) {
			return None;
		}

		let arc_bytes: Arc<[u8]> = Arc::from(vec_bytes.into_boxed_slice());
		if let Ok(mut cache) = self.file_cache.lock() {
			Self::evict_if_at_capacity(&mut cache, &cache_key);

			cache.insert(
				cache_key,
				CachedBlob {
					len,
					modified,
					bytes: Arc::clone(&arc_bytes),
				},
			);
		}
		Some(arc_bytes)
	}

	/// Capture the current state of workspace files.
	/// If `files_filter` is `None`, non-ignored, non-secret UTF-8/text workspace files up to
	/// `MAX_CHECKPOINT_FILE_BYTES` (and `MAX_CHECKPOINT_TOTAL_BYTES` overall) are captured.
	pub fn save(
		&self,
		name: Option<&str>,
		note: Option<&str>,
		files_filter: Option<&[String]>,
	) -> Result<WorkspaceCheckpoint, ToolExecutionError> {
		let checkpoint_name = if let Some(n) = name {
			let trimmed = n.trim();
			if trimmed.is_empty() {
				return Err(ToolExecutionError::other("checkpoint name cannot be empty"));
			}
			trimmed.to_string()
		} else {
			let mut cnt = self.auto_counter.lock().unwrap_or_else(|e| e.into_inner());
			let n = format!("checkpoint-{}", *cnt);
			*cnt += 1;
			n
		};

		let active_root = workspace_root();
		let root = active_root.as_path();
		let mut files = HashMap::new();
		let mut total_bytes = 0usize;
		let mut skipped_files = 0usize;
		let mut hit_cap = false;
		let mut build_inputs_complete = true;
		let scoped = active_task_scope().filter(|s| !s.is_unrestricted());

		if let Some(target_files) = files_filter {
			for rel in target_files {
				let resolved = resolve_workspace_write_path(rel)?;
				let rel_path = display_relative(&resolved);
				match fs::symlink_metadata(&resolved) {
					Ok(meta) if meta.file_type().is_symlink() => {
						return Err(ToolExecutionError::other(format!(
							"refusing to snapshot symlink '{rel_path}'"
						)));
					}
					Ok(meta) if meta.is_file() => {
						let bytes = read_bounded_bytes(&resolved, MAX_CHECKPOINT_FILE_BYTES)?;
						total_bytes = total_bytes.saturating_add(bytes.len());
						let arc: Arc<[u8]> = Arc::from(bytes.into_boxed_slice());
						files.insert(rel_path, Some(arc));
					}
					_ => {
						files.insert(rel_path, None);
					}
				}
			}
		} else {
			let mut candidates = Vec::new();
			let mut crawl_capped = false;
			collect_workspace_files(
				root,
				root,
				&mut candidates,
				&mut skipped_files,
				&mut crawl_capped,
				&mut build_inputs_complete,
			)?;
			if crawl_capped {
				hit_cap = true;
			}

			for (rel_path, abs_path, meta) in candidates {
				if let Some(scope) = &scoped
					&& !scope.allows_write_rel(&rel_path)
				{
					continue;
				}
				let file_len = meta.len() as usize;
				if total_bytes.saturating_add(file_len) > MAX_CHECKPOINT_TOTAL_BYTES {
					skipped_files += 1;
					hit_cap = true;
					continue;
				}
				if let Some(arc) = self.read_cached_blob(&rel_path, &abs_path, &meta, false) {
					total_bytes = total_bytes.saturating_add(arc.len());
					files.insert(rel_path, Some(arc));
				} else {
					skipped_files += 1;
				}
			}
		}

		let source_revision = if files_filter.is_none()
			&& !hit_cap
			&& skipped_files == 0
			&& scoped.is_none()
			&& build_inputs_complete
		{
			source_revision_from_captured(
				root,
				files.iter().filter_map(|(path, bytes)| {
					bytes.as_deref().map(|bytes| (path.as_str(), bytes))
				}),
			)
		} else {
			None
		};

		let is_full = files_filter.is_none() && !hit_cap;
		let cp = WorkspaceCheckpoint {
			name: checkpoint_name,
			root: active_root.clone(),
			created_at: SystemTime::now(),
			files,
			total_bytes,
			source_revision,
			skipped_files,
			note: note.map(|s| s.to_string()),
			is_full,
		};

		let mut lock = self.checkpoints.lock().unwrap_or_else(|e| e.into_inner());
		if let Some(pos) = lock
			.iter()
			.position(|c| c.root == active_root && c.name == cp.name)
		{
			lock[pos] = cp.clone();
		} else {
			if lock.len() >= MAX_SAVED_CHECKPOINTS {
				// Evict oldest snapshot while preserving `auto:last-turn` for `/undo`.
				if let Some(evict_idx) = lock.iter().position(|c| c.name != "auto:last-turn") {
					lock.remove(evict_idx);
				} else {
					lock.remove(0);
				}
			}
			lock.push(cp.clone());
		}

		Ok(cp)
	}

	/// Restore workspace to the given checkpoint name (or latest if `None`).
	pub fn restore(
		&self,
		name: Option<&str>,
	) -> Result<(String, Vec<String>), ToolExecutionError> {
		let active_root = workspace_root();
		let root = active_root.as_path();
		let cp = {
			let lock = self.checkpoints.lock().unwrap_or_else(|e| e.into_inner());
			let mut scoped = lock.iter().filter(|c| c.root == active_root);
			if let Some(n) = name {
				scoped.find(|c| c.name == n).cloned().ok_or_else(|| {
					ToolExecutionError::other(format!("checkpoint '{n}' not found"))
				})?
			} else {
				scoped.next_back().cloned().ok_or_else(|| {
					ToolExecutionError::other("no checkpoints available to restore")
				})?
			}
		};

		let mut restored = Vec::new();

		for rel_path in cp.files.keys() {
			let abs_path = root.join(rel_path);
			if !is_secret_path(&abs_path) {
				ensure_workspace_write_allowed(&abs_path)?;
			}
		}

		// 1. Restore all captured files atomically.
		for (rel_path, maybe_bytes) in &cp.files {
			let abs_path = root.join(rel_path);
			if is_secret_path(&abs_path) {
				continue;
			}
			match maybe_bytes {
				Some(bytes) => {
					// Fast metadata gate: same file length means we only need a byte
					// comparison (served from the stat-keyed cache when possible) before
					// deciding to write. Identical files keep their mtime and inode, so
					// Cargo does not rebuild the entire workspace on every restore.
					let identical = match fs::metadata(&abs_path) {
						Ok(meta) if meta.is_file() && meta.len() == bytes.len() as u64 => {
							match self.read_cached_blob(rel_path, &abs_path, &meta, true) {
								Some(current) => current.as_ref() == bytes.as_ref(),
								None => fs::read(&abs_path)
									.map(|current| current.as_slice() == bytes.as_ref())
									.unwrap_or(false),
							}
						}
						_ => false,
					};
					if !identical {
						atomic_write_file(&abs_path, bytes.as_ref())?;
						let modified = fs::metadata(&abs_path)
							.ok()
							.and_then(|meta| meta.modified().ok());
						if let Ok(mut cache) = self.file_cache.lock() {
							Self::evict_if_at_capacity(&mut cache, rel_path);
							cache.insert(
								rel_path.clone(),
								CachedBlob {
									len: bytes.len() as u64,
									modified,
									bytes: Arc::clone(bytes),
								},
							);
						}
						restored.push(format!("reverted: {rel_path}"));
					}
				}

				None => {
					if let Ok(meta) = fs::symlink_metadata(&abs_path)
						&& meta.is_file()
						&& fs::remove_file(&abs_path).is_ok()
					{
						restored.push(format!("deleted new file: {rel_path}"));
					}
				}
			}
		}

		// 2. For full snapshots, remove only newly created *eligible* source/text files
		// (never deleting secrets, symlinks, binary assets, or >2 MiB files that are excluded by design).
		if cp.is_full {
			let mut current_files = Vec::new();
			let mut dummy_skipped = 0usize;
			let mut crawl_capped = false;
			let mut dummy_build_inputs_complete = true;
			if collect_workspace_files(
				root,
				root,
				&mut current_files,
				&mut dummy_skipped,
				&mut crawl_capped,
				&mut dummy_build_inputs_complete,
			)
			.is_ok()
				&& !crawl_capped
			{
				for (rel_path, abs_path, _meta) in current_files {
					if !cp.files.contains_key(&rel_path)
						&& !is_secret_path(&abs_path)
						&& ensure_workspace_write_allowed(&abs_path).is_ok()
						&& let Ok(bytes) = fs::read(&abs_path)
						&& !has_nul_byte(&bytes)
						&& fs::remove_file(&abs_path).is_ok()
					{
						restored.push(format!("deleted untracked file: {rel_path}"));
					}
				}
			}
		}

		active_verify_tracker().clear_after_restore();

		Ok((cp.name, restored))
	}

	/// List all saved checkpoints.
	pub fn list(&self) -> Vec<(String, usize, Option<String>)> {
		let active_root = workspace_root();
		let lock = self.checkpoints.lock().unwrap_or_else(|e| e.into_inner());
		lock.iter()
			.filter(|c| c.root == active_root)
			.map(|c| (c.name.clone(), c.files.len(), c.note.clone()))
			.collect()
	}

	/// Additive provenance projection; the legacy `list()` signature remains unchanged.
	/// The current package is hashed at most once per listing, and not at all if every
	/// checkpoint has unknown provenance.
	pub fn list_with_provenance(&self) -> Vec<CheckpointListEntry> {
		let active_root = workspace_root();
		let lock = self.checkpoints.lock().unwrap_or_else(|e| e.into_inner());
		let current = lock
			.iter()
			.any(|cp| cp.root == active_root && cp.source_revision.is_some())
			.then(|| source_revision_at(&active_root))
			.flatten();
		lock.iter()
			.filter(|cp| cp.root == active_root)
			.map(|cp| CheckpointListEntry {
				name: cp.name.clone(),
				file_count: cp.files.len(),
				note: cp.note.clone(),
				provenance: CheckpointProvenance {
					current_matches: compare_source_revisions(
						cp.source_revision.as_ref(),
						current.as_ref(),
					),
					source_revision: cp.source_revision.clone(),
				},
			})
			.collect()
	}

	/// Diff current workspace against checkpoint.
	pub fn diff(&self, name: Option<&str>) -> Result<Vec<String>, ToolExecutionError> {
		let active_root = workspace_root();
		let cp = {
			let lock = self.checkpoints.lock().unwrap_or_else(|e| e.into_inner());
			let mut scoped = lock.iter().filter(|c| c.root == active_root);
			if let Some(n) = name {
				scoped.find(|c| c.name == n).cloned().ok_or_else(|| {
					ToolExecutionError::other(format!("checkpoint '{n}' not found"))
				})?
			} else {
				scoped
					.next_back()
					.cloned()
					.ok_or_else(|| ToolExecutionError::other("no checkpoints available"))?
			}
		};

		let root = active_root.as_path();
		let mut changes = Vec::new();

		for (rel_path, maybe_bytes) in &cp.files {
			let abs_path = root.join(rel_path);
			match maybe_bytes {
				Some(saved_bytes) => match fs::symlink_metadata(&abs_path) {
					Ok(meta) if meta.is_file() => {
						if meta.len() != saved_bytes.len() as u64 {
							changes.push(format!("modified: {rel_path}"));
						} else if let Ok(curr_bytes) = fs::read(&abs_path)
							&& curr_bytes.as_slice() != saved_bytes.as_ref()
						{
							changes.push(format!("modified: {rel_path}"));
						}
					}
					_ => {
						changes.push(format!("deleted: {rel_path}"));
					}
				},
				None => {
					if abs_path.exists() {
						changes.push(format!("added: {rel_path}"));
					}
				}
			}
		}

		changes.sort();
		let added = collect_added_files_since(&cp);
		for rel_path in &added.paths {
			changes.push(format!("added after checkpoint: {rel_path}"));
		}
		let note = added.omission_note();
		if !note.is_empty() {
			changes.push(note);
		}
		Ok(changes)
	}

	/// Diff plus source provenance, computing the current fingerprint only when useful.
	pub fn diff_with_provenance(
		&self,
		name: Option<&str>,
	) -> Result<(Vec<String>, CheckpointProvenance), ToolExecutionError> {
		let changes = self.diff(name)?;
		let provenance = self.get_checkpoint_provenance(name)?;
		Ok((changes, provenance))
	}

	pub(crate) fn get_checkpoint_provenance(
		&self,
		name: Option<&str>,
	) -> Result<CheckpointProvenance, ToolExecutionError> {
		let active_root = workspace_root();
		let source_revision = {
			let lock = self.checkpoints.lock().unwrap_or_else(|e| e.into_inner());
			let mut scoped = lock.iter().filter(|cp| cp.root == active_root);
			let cp = if let Some(name) = name {
				scoped.find(|cp| cp.name == name).ok_or_else(|| {
					ToolExecutionError::other(format!("checkpoint '{name}' not found"))
				})?
			} else {
				scoped
					.next_back()
					.ok_or_else(|| ToolExecutionError::other("no checkpoints available"))?
			};
			cp.source_revision.clone()
		};
		// Unknown checkpoint provenance never justifies hashing current source and never
		// turns into a claimed match or mismatch.
		let current = source_revision
			.as_ref()
			.and_then(|_| source_revision_at(&active_root));
		let current_matches =
			compare_source_revisions(source_revision.as_ref(), current.as_ref());
		Ok(CheckpointProvenance {
			source_revision,
			current_matches,
		})
	}

	/// Return the name of the latest saved checkpoint, if any.
	pub fn latest_checkpoint_name(&self) -> Option<String> {
		let active_root = workspace_root();
		let lock = self.checkpoints.lock().unwrap_or_else(|e| e.into_inner());
		lock.iter()
			.rfind(|c| c.root == active_root)
			.map(|c| c.name.clone())
	}

	/// Return a clone of a checkpoint's files map (`Arc<[u8]>` values clone in O(files) without copying bytes).
	pub fn get_checkpoint_files(
		&self,
		name: &str,
	) -> Result<(String, CheckpointFilesMap), ToolExecutionError> {
		let active_root = workspace_root();
		let lock = self.checkpoints.lock().unwrap_or_else(|e| e.into_inner());
		let cp = if name.is_empty() {
			lock.iter()
				.rfind(|c| c.root == active_root)
				.ok_or_else(|| ToolExecutionError::other("no checkpoints available"))?
		} else {
			lock.iter()
				.find(|c| c.root == active_root && c.name == name)
				.ok_or_else(|| {
					ToolExecutionError::other(format!("checkpoint '{name}' not found"))
				})?
		};
		Ok((cp.name.clone(), cp.files.clone()))
	}
	/// Return the bounded set of eligible files created after the named checkpoint.
	pub fn get_checkpoint_added_files(
		&self,
		name: &str,
	) -> Result<AddedFilesSince, ToolExecutionError> {
		let active_root = workspace_root();
		let cp = {
			let lock = self.checkpoints.lock().unwrap_or_else(|e| e.into_inner());
			if name.is_empty() {
				lock.iter()
					.rfind(|c| c.root == active_root)
					.cloned()
					.ok_or_else(|| ToolExecutionError::other("no checkpoints available"))?
			} else {
				lock.iter()
					.find(|c| c.root == active_root && c.name == name)
					.cloned()
					.ok_or_else(|| {
						ToolExecutionError::other(format!("checkpoint '{name}' not found"))
					})?
			}
		};
		Ok(collect_added_files_since(&cp))
	}
}

/// Collect eligible workspace files created after a full checkpoint, sorted for
/// deterministic output and capped so a busy workspace cannot flood the diff.
/// Scoped checkpoints only track their explicitly requested files, so there is
/// nothing to add for them.
fn collect_added_files_since(cp: &WorkspaceCheckpoint) -> AddedFilesSince {
	let mut out = AddedFilesSince::default();
	if !cp.is_full {
		return out;
	}

	let root = cp.root.as_path();
	let mut candidates = Vec::new();
	let mut skipped = 0usize;
	let mut crawl_capped = false;
	let mut build_inputs_complete = true;
	if collect_workspace_files(
		root,
		root,
		&mut candidates,
		&mut skipped,
		&mut crawl_capped,
		&mut build_inputs_complete,
	)
	.is_err()
	{
		return out;
	}
	out.scan_capped = crawl_capped;

	let scoped = active_task_scope().filter(|s| !s.is_unrestricted());
	for (rel_path, abs_path, _meta) in candidates {
		if cp.files.contains_key(&rel_path) || is_secret_path(&abs_path) {
			continue;
		}
		if let Some(scope) = &scoped
			&& !scope.allows_write_rel(&rel_path)
		{
			continue;
		}
		// Match restore/save eligibility: binary assets are not diffable text.
		if fs::read(&abs_path)
			.map(|bytes| has_nul_byte(&bytes))
			.unwrap_or(false)
		{
			continue;
		}
		if out.paths.len() < MAX_CHECKPOINT_ADDED_FILES {
			out.paths.push(rel_path);
		} else {
			out.omitted += 1;
		}
	}
	out.paths.sort();
	out
}

/// Walk `current` without following symlinks, skipping `IGNORED_DIRS`, secret files, and
/// files larger than `MAX_CHECKPOINT_FILE_BYTES`.
fn collect_workspace_files(
	current: &Path,
	root: &Path,
	out: &mut Vec<(String, PathBuf, fs::Metadata)>,
	skipped: &mut usize,
	crawl_capped: &mut bool,
	build_inputs_complete: &mut bool,
) -> Result<(), ToolExecutionError> {
	if *crawl_capped {
		*build_inputs_complete = false;
		return Ok(());
	}
	let rd = match fs::read_dir(current) {
		Ok(rd) => rd,
		Err(_) => {
			if path_is_under_package_source(root, current) {
				*build_inputs_complete = false;
			}
			return Ok(());
		}
	};

	for entry in rd.flatten() {
		if out.len() >= MAX_CHECKPOINT_FILES {
			*crawl_capped = true;
			*build_inputs_complete = false;
			return Ok(());
		}

		// `entry.file_type()` inspects `lstat` directly without following symlinks!
		let Ok(ft) = entry.file_type() else {
			if path_is_under_package_source(root, &entry.path()) {
				*build_inputs_complete = false;
			}
			continue;
		};
		if ft.is_symlink() {
			if path_is_under_package_source(root, &entry.path()) {
				*build_inputs_complete = false;
			}
			continue;
		}

		let path = entry.path();
		let fname = entry.file_name();
		let fname_str = fname.to_string_lossy();

		if ft.is_dir() {
			if IGNORED_DIRS.contains(&fname_str.as_ref()) {
				if path_is_under_package_source(root, &path) {
					*build_inputs_complete = false;
				}
				continue;
			}
			collect_workspace_files(
				&path,
				root,
				out,
				skipped,
				crawl_capped,
				build_inputs_complete,
			)?;
		} else if ft.is_file() {
			if is_secret_path(&path) {
				if path_is_under_package_source(root, &path) {
					*build_inputs_complete = false;
				}
				continue;
			}
			let Ok(meta) = entry.metadata() else {
				if path_is_under_package_source(root, &path) {
					*build_inputs_complete = false;
				}
				continue;
			};
			if meta.len() > MAX_CHECKPOINT_FILE_BYTES {
				*skipped += 1;
				continue;
			}
			let rel = match path.strip_prefix(root) {
				Ok(r) => r.to_string_lossy().replace('\\', "/"),
				Err(_) => continue,
			};
			out.push((rel, path, meta));
		}
	}
	Ok(())
}

fn path_is_under_package_source(root: &Path, path: &Path) -> bool {
	path.strip_prefix(root).is_ok_and(|relative| {
		relative
			.components()
			.next()
			.is_some_and(|component| component.as_os_str() == "src")
	})
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct CheckpointArgs {
	/// Action: 'save', 'restore', 'list', or 'diff'
	pub action: String,
	/// Optional checkpoint identifier (e.g. 'before-refactor', 'checkpoint-1')
	#[serde(default)]
	pub name: Option<String>,
	/// Optional descriptive note when saving
	#[serde(default)]
	pub note: Option<String>,
	/// Optional list of specific files to include (default: all workspace source files)
	#[serde(default)]
	pub files: Option<Vec<String>>,
}

pub struct CheckpointWorkspace;

impl rig::tool::Tool for CheckpointWorkspace {
	const NAME: &'static str = "checkpoint_workspace";
	type Error = ToolExecutionError;
	type Args = CheckpointArgs;
	type Output = String;

	fn description(&self) -> String {
		"Workspace snapshot manager: 'save', 'restore' (revert changes), 'list', or 'diff'."
			.to_string()
	}

	fn parameters(&self) -> Value {
		json!({
			"type": "object",
			"required": ["action"],
			"properties": {
				"action": {
					"type": "string",
					"enum": ["save", "restore", "list", "diff"],
					"description": "Action: save, restore, list, diff"
				},
				"name": {
					"type": "string",
					"description": "Optional checkpoint name (default: auto on save, latest on restore/diff)"
				},
				"note": {
					"type": "string",
					"description": "Optional note on save"
				},
				"files": {
					"type": "array",
					"items": { "type": "string" },
					"description": "Optional file paths to track"
				}
			}
		})
	}

	async fn call(
		&self,
		_ctx: &mut rig::tool::ToolContext,
		args: Self::Args,
	) -> Result<Self::Output, Self::Error> {
		checkpoint_exec(args)
	}
}

pub(super) fn checkpoint_exec(args: CheckpointArgs) -> Result<String, ToolExecutionError> {
	match args.action.as_str() {
		"save" => {
			let cp = CHECKPOINT_MGR.save(
				args.name.as_deref(),
				args.note.as_deref(),
				args.files.as_deref(),
			)?;
			let note_suffix = cp
				.note
				.as_deref()
				.map(|n| format!(" ({n})"))
				.unwrap_or_default();
			let skip_suffix = if cp.skipped_files > 0 {
				format!(", {} large/binary skipped", cp.skipped_files)
			} else {
				String::new()
			};
			let provenance = CheckpointProvenance {
				current_matches: compare_source_revisions(
					cp.source_revision.as_ref(),
					cp.source_revision.as_ref(),
				),
				source_revision: cp.source_revision.clone(),
			};
			Ok(format!(
				"checkpoint_workspace: saved '{}' [{} files, {:.1} KiB{skip_suffix}]{note_suffix}{}",
				cp.name,
				cp.files.len(),
				cp.total_bytes as f64 / 1024.0,
				provenance.suffix(),
			))
		}
		"restore" => {
			let (name, reverted) = CHECKPOINT_MGR.restore(args.name.as_deref())?;
			if reverted.is_empty() {
				Ok(format!(
					"checkpoint_workspace: restored '{name}' (workspace was already identical, 0 files reverted)"
				))
			} else {
				Ok(format!(
					"checkpoint_workspace: restored '{name}' ({} file change(s) reverted):\n{}",
					reverted.len(),
					reverted.join("\n")
				))
			}
		}
		"list" => {
			let list = CHECKPOINT_MGR.list_with_provenance();
			if list.is_empty() {
				return Ok("checkpoint_workspace: 0 saved checkpoints".to_string());
			}
			let lines: Vec<String> = list
				.iter()
				.map(|entry| {
					let note = entry
						.note
						.as_deref()
						.map(|s| format!(" — {s}"))
						.unwrap_or_default();
					let provenance = CheckpointProvenance {
						source_revision: entry.provenance.source_revision.clone(),
						current_matches: entry.provenance.current_matches,
					};
					format!(
						"• {} ({} files){note}{}",
						entry.name,
						entry.file_count,
						provenance.suffix()
					)
				})
				.collect();
			Ok(format!(
				"checkpoint_workspace: {} checkpoint(s):\n{}",
				list.len(),
				lines.join("\n")
			))
		}
		"diff" => {
			let (diffs, provenance) =
				CHECKPOINT_MGR.diff_with_provenance(args.name.as_deref())?;
			if diffs.is_empty() {
				Ok(format!(
					"checkpoint_workspace: 0 modifications relative to checkpoint ✓{}",
					provenance.suffix()
				))
			} else {
				Ok(format!(
					"checkpoint_workspace: {} modified file(s) relative to checkpoint{}:\n{}",
					diffs.len(),
					provenance.suffix(),
					diffs.join("\n")
				))
			}
		}
		other => Err(ToolExecutionError::other(format!(
			"unknown checkpoint action '{other}'; supported: 'save', 'restore', 'list', 'diff'"
		))),
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::loop_v1::tools::workspace::{SwarmTaskContext, with_task_workspace};
	use std::sync::atomic::{AtomicUsize, Ordering};

	static DIFF_ADDED_SEQ: AtomicUsize = AtomicUsize::new(1);
	fn temp_package(label: &str) -> std::path::PathBuf {
		let seq = DIFF_ADDED_SEQ.fetch_add(1, Ordering::Relaxed);
		let root = std::env::temp_dir().join(format!("agent-loop-cp-rev-{label}-{seq}"));
		let _ = std::fs::remove_dir_all(&root);
		std::fs::create_dir_all(root.join("src")).unwrap();
		std::fs::write(
			root.join("Cargo.toml"),
			"[package]\nname = \"fixture\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
		)
		.unwrap();
		std::fs::write(root.join("build.rs"), "fn main() {}\n").unwrap();
		std::fs::write(
			root.join("src/lib.rs"),
			"pub fn original() -> bool { true }\n",
		)
		.unwrap();
		root
	}

	#[tokio::test]
	async fn checkpoint_source_revision_is_exact_stale_legacy_and_partial_aware() {
		let root = temp_package("provenance");
		let cleanup_root = root.clone();
		with_task_workspace(
			SwarmTaskContext::new_root(0, 1)
				.with_worktree(root.clone())
				.with_fresh_verification(),
			async move {
				let mgr = CheckpointManager::new();
				let cp = mgr.save(Some("exact"), None, None).unwrap();
				let exact = crate::loop_v1::build_info::source_revision_at(&root).unwrap();
				assert_eq!(cp.source_revision, Some(exact.clone()));
				assert_eq!(
					mgr.get_checkpoint_provenance(Some("exact"))
						.unwrap()
						.current_matches,
					Some(true)
				);
				std::fs::write(
					root.join("src/lib.rs"),
					"pub fn original() -> bool { false }\n",
				)
				.unwrap();
				assert_eq!(
					mgr.get_checkpoint_provenance(Some("exact"))
						.unwrap()
						.current_matches,
					Some(false)
				);
				let partial = mgr
					.save(Some("partial"), None, Some(&["src/lib.rs".to_string()]))
					.unwrap();
				assert!(!partial.is_full);
				assert!(partial.source_revision.is_none());
				let partial_view = mgr.get_checkpoint_provenance(Some("partial")).unwrap();
				assert!(partial_view.source_revision.is_none());
				assert_eq!(partial_view.current_matches, None);
				let mut legacy = cp.clone();
				legacy.name = "legacy".to_string();
				legacy.source_revision = None;
				let legacy_view = CheckpointProvenance {
					source_revision: legacy.source_revision.clone(),
					current_matches: compare_source_revisions(
						legacy.source_revision.as_ref(),
						Some(&exact),
					),
				};
				assert_eq!(legacy_view.current_matches, None);
				assert!(legacy_view.suffix().contains("source_rev=unknown"));
				assert!(legacy_view.suffix().contains("current_match=unknown"));
			},
		)
		.await;
		let _ = std::fs::remove_dir_all(cleanup_root);
	}

	#[tokio::test]
	async fn scoped_checkpoint_does_not_claim_source_provenance() {
		let root = temp_package("scoped-provenance");
		let cleanup_root = root.clone();
		let mut context = SwarmTaskContext::new_root(0, 1)
			.with_worktree(root.clone())
			.with_fresh_verification();
		context.scope.owns = vec!["src/lib.rs".to_string()];
		with_task_workspace(context, async move {
			let mgr = CheckpointManager::new();
			let cp = mgr.save(Some("scoped"), None, None).unwrap();
			assert!(cp.source_revision.is_none());
			let view = mgr.get_checkpoint_provenance(Some("scoped")).unwrap();
			assert!(view.source_revision.is_none());
			assert_eq!(view.current_matches, None);
		})
		.await;
		let _ = std::fs::remove_dir_all(cleanup_root);
	}

	#[tokio::test]
	async fn restore_invalidates_verified_source_without_testing_restored_bytes() {
		let root = temp_package("restore-provenance");
		let cleanup_root = root.clone();
		with_task_workspace(
			SwarmTaskContext::new_root(0, 1)
				.with_worktree(root.clone())
				.with_fresh_verification(),
			async move {
				let mgr = CheckpointManager::new();
				let cp = mgr.save(Some("before"), None, None).unwrap();
				let generation = active_verify_tracker().current_generation();
				assert!(
					active_verify_tracker()
						.record_full_verify_for_gen(generation, cp.source_revision.clone())
				);
				assert!(active_verify_tracker().verified_source_revision().is_some());
				std::fs::write(
					root.join("src/lib.rs"),
					"pub fn original() -> bool { false }\n",
				)
				.unwrap();
				let report = mgr.restore(None).unwrap();
				assert!(!report.1.is_empty());
				assert!(active_verify_tracker().verified_source_revision().is_none());
				let restored = crate::loop_v1::build_info::source_revision_at(&root);
				assert_eq!(restored, cp.source_revision);
				assert!(active_verify_tracker().verified_source_revision().is_none());
			},
		)
		.await;
		let _ = std::fs::remove_dir_all(cleanup_root);
	}

	#[tokio::test]
	async fn checkpoint_diff_reports_files_added_after_full_snapshot() {
		let root = std::env::temp_dir().join(format!(
			"checkpoint-added-{}-{}",
			std::process::id(),
			DIFF_ADDED_SEQ.fetch_add(1, Ordering::Relaxed)
		));
		let _ = fs::remove_dir_all(&root);
		fs::create_dir_all(root.join("src")).unwrap();
		fs::write(root.join("src/existing.rs"), "fn existing() {}\n").unwrap();

		let mgr = CheckpointManager::new();
		let ctx = SwarmTaskContext::new_root(1, 4).with_worktree(root.clone());
		with_task_workspace(ctx, async {
			let cp = mgr.save(Some("added-files-cp"), None, None).unwrap();
			assert!(cp.is_full);
			assert!(mgr.diff(Some("added-files-cp")).unwrap().is_empty());

			fs::write(root.join("src/added.rs"), "fn added() {}\n").unwrap();
			let diffs = mgr.diff(Some("added-files-cp")).unwrap();
			assert!(
				diffs.contains(&"added after checkpoint: src/added.rs".to_string()),
				"{diffs:?}"
			);
			assert!(!diffs.iter().any(|line| line.contains("src/existing.rs")));
		})
		.await;

		let _ = fs::remove_dir_all(&root);
	}

	#[test]
	fn checkpoint_save_list_and_restore_cycle() {
		let mgr = CheckpointManager::new();

		let cp = mgr
			.save(
				Some("test-cp"),
				Some("unit test"),
				Some(&["Cargo.toml".to_string()]),
			)
			.unwrap();
		assert_eq!(cp.name, "test-cp");
		assert_eq!(cp.files.len(), 1);

		let list = mgr.list();
		assert_eq!(list.len(), 1);
		assert_eq!(list[0].0, "test-cp");

		let diffs = mgr.diff(Some("test-cp")).unwrap();
		assert!(diffs.is_empty());
		assert!(!cp.is_full);
	}

	#[test]
	fn checkpoint_full_snapshot_reuses_arc_buffers_and_bounds_ring() {
		let mgr = CheckpointManager::new();

		let cp1 = mgr.save(Some("auto:last-turn"), None, None).unwrap();
		let cp2 = mgr.save(Some("second-cp"), None, None).unwrap();
		assert!(cp1.is_full);
		assert!(cp2.is_full);
		assert!(cp1.files.len() > 1);
		assert!(
			!cp1.files.contains_key(".env.toml"),
			"secret files must never be captured in checkpoints"
		);

		// Unchanged Cargo.toml must share the exact same Arc<[u8]> allocation!
		let b1 = cp1.files.get("Cargo.toml").unwrap().as_ref().unwrap();
		let b2 = cp2.files.get("Cargo.toml").unwrap().as_ref().unwrap();
		assert!(Arc::ptr_eq(b1, b2));

		// Ring-buffer cap enforcement while keeping `auto:last-turn`
		for idx in 0..(MAX_SAVED_CHECKPOINTS + 5) {
			mgr.save(
				Some(&format!("ring-{idx}")),
				None,
				Some(&["Cargo.toml".to_string()]),
			)
			.unwrap();
		}
		let list = mgr.list();
		assert_eq!(list.len(), MAX_SAVED_CHECKPOINTS);
		assert!(list.iter().any(|(name, ..)| name == "auto:last-turn"));
	}
	#[test]
	fn restore_skips_identical_files_and_reverts_only_changes() {
		use std::{
			sync::atomic::{AtomicUsize, Ordering},
			time::Duration,
		};

		struct Sandbox {
			abs: std::path::PathBuf,
			rel: String,
		}
		impl Sandbox {
			fn new(tag: &str) -> Self {
				static SEQ: AtomicUsize = AtomicUsize::new(0);
				let rel = format!(
					"target/checkpoint_restore_tests/{tag}_{}_{}",
					std::process::id(),
					SEQ.fetch_add(1, Ordering::Relaxed)
				);
				let abs = WORKSPACE_ROOT.join(&rel);
				fs::create_dir_all(&abs).unwrap();
				Self { abs, rel }
			}
			fn rel(&self, name: &str) -> String {
				format!("{}/{name}", self.rel)
			}
			fn abs(&self, name: &str) -> std::path::PathBuf {
				self.abs.join(name)
			}
		}
		impl Drop for Sandbox {
			fn drop(&mut self) {
				let _ = fs::remove_dir_all(&self.abs);
			}
		}

		let sb = Sandbox::new("mtime");
		let stable = sb.rel("stable.txt");
		let edited = sb.rel("edited.txt");
		let removed = sb.rel("removed.txt");
		let added = sb.rel("added.txt");
		fs::write(sb.abs("stable.txt"), b"stable bytes").unwrap();
		fs::write(sb.abs("edited.txt"), b"original bytes").unwrap();
		fs::write(sb.abs("removed.txt"), b"removed bytes").unwrap();

		let mgr = CheckpointManager::new();
		let cp = mgr
			.save(
				Some("restore-case"),
				None,
				Some(&[
					stable.clone(),
					edited.clone(),
					removed.clone(),
					added.clone(),
				]),
			)
			.unwrap();
		assert!(!cp.is_full);
		assert_eq!(cp.files.len(), 4);
		assert!(cp.files.get(&stable).unwrap().is_some());
		assert!(cp.files.get(&removed).unwrap().is_some());
		assert!(cp.files.get(&added).unwrap().is_none());

		// Diverge from the snapshot: one edit, one deletion, one newly created file.
		fs::write(sb.abs("edited.txt"), b"edited bytes").unwrap();
		fs::remove_file(sb.abs("removed.txt")).unwrap();
		fs::write(sb.abs("added.txt"), b"new file").unwrap();

		// Give the untouched file a distinctive mtime so a rewrite is unmistakable.
		let fixed_mtime = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
		fs::File::options()
			.write(true)
			.open(sb.abs("stable.txt"))
			.unwrap()
			.set_modified(fixed_mtime)
			.unwrap();
		let before_meta = fs::metadata(sb.abs("stable.txt")).unwrap();
		assert_eq!(before_meta.modified().unwrap(), fixed_mtime);
		#[cfg(unix)]
		let before_ino = {
			use std::os::unix::fs::MetadataExt;
			before_meta.ino()
		};

		let (name, restored) = mgr.restore(Some("restore-case")).unwrap();
		assert_eq!(name, "restore-case");
		assert_eq!(
			restored.len(),
			3,
			"unexpected restore summary: {restored:?}"
		);
		assert!(
			restored
				.iter()
				.any(|line| line == &format!("reverted: {edited}"))
		);
		assert!(
			restored
				.iter()
				.any(|line| line == &format!("reverted: {removed}"))
		);
		assert!(
			restored
				.iter()
				.any(|line| line == &format!("deleted new file: {added}"))
		);
		assert!(!restored.iter().any(|line| line.contains(stable.as_str())));

		// The identical file was never rewritten: exact mtime and inode preserved.
		let after_meta = fs::metadata(sb.abs("stable.txt")).unwrap();
		assert_eq!(after_meta.modified().unwrap(), fixed_mtime);
		assert_eq!(after_meta.len(), before_meta.len());
		#[cfg(unix)]
		{
			use std::os::unix::fs::MetadataExt;
			assert_eq!(after_meta.ino(), before_ino, "unchanged file was rewritten");
		}
		assert_eq!(
			fs::read(sb.abs("stable.txt")).unwrap(),
			b"stable bytes".to_vec()
		);

		// Modified and deleted files were restored; the new file was removed.
		assert_eq!(
			fs::read(sb.abs("edited.txt")).unwrap(),
			b"original bytes".to_vec()
		);
		assert_eq!(
			fs::read(sb.abs("removed.txt")).unwrap(),
			b"removed bytes".to_vec()
		);
		assert!(!sb.abs("added.txt").exists());

		// Written files are primed in the cache with the exact checkpoint Arc.
		let cache = mgr.file_cache.lock().unwrap();
		let cached = cache.get(&edited).expect("restored file must be cached");
		assert_eq!(cached.len, b"original bytes".len() as u64);
		assert!(cached.modified.is_some());
		let expected = cp.files.get(&edited).unwrap().as_ref().unwrap();
		assert!(Arc::ptr_eq(&cached.bytes, expected));
	}

	#[test]
	fn cache_eviction_keeps_checkpoint_referenced_blobs() {
		let mgr = CheckpointManager::new();
		let mut live_files: CheckpointFilesMap = HashMap::new();
		let mut hot_keys = Vec::new();
		{
			let mut cache = mgr.file_cache.lock().unwrap();
			for idx in 0..MAX_FILE_CACHE_ENTRIES {
				let key = format!("cached-{idx}");
				let bytes: Arc<[u8]> =
					Arc::from(format!("blob-{idx}").into_bytes().into_boxed_slice());
				if idx < 2 {
					hot_keys.push(key.clone());
					live_files.insert(key.clone(), Some(Arc::clone(&bytes)));
				}
				cache.insert(
					key,
					CachedBlob {
						len: bytes.len() as u64,
						modified: None,
						bytes,
					},
				);
			}
		}
		let live = WorkspaceCheckpoint {
			name: "live".to_string(),
			root: WORKSPACE_ROOT.clone(),
			created_at: SystemTime::now(),
			files: live_files,
			total_bytes: 0,
			source_revision: None,
			skipped_files: 0,
			note: None,
			is_full: false,
		};

		let probe = "__eviction_probe__".to_string();
		let cargo = WORKSPACE_ROOT.join("Cargo.toml");
		let meta = fs::metadata(&cargo).unwrap();
		assert!(mgr.read_cached_blob(&probe, &cargo, &meta, true).is_some());

		let cache = mgr.file_cache.lock().unwrap();
		assert!(
			cache.len() < MAX_FILE_CACHE_ENTRIES,
			"cache stayed saturated"
		);
		assert!(!cache.contains_key("cached-2"), "cold blob was not evicted");
		for key in &hot_keys {
			let hit = cache.get(key).expect("referenced blob was evicted");
			let expected = live.files.get(key).unwrap().as_ref().unwrap();
			assert!(Arc::ptr_eq(&hit.bytes, expected));
		}
		assert!(cache.contains_key(&probe));
	}

	#[test]
	fn cache_eviction_halves_when_every_blob_is_referenced() {
		let mgr = CheckpointManager::new();
		let mut keep_alive = Vec::with_capacity(MAX_FILE_CACHE_ENTRIES);
		{
			let mut cache = mgr.file_cache.lock().unwrap();
			for idx in 0..MAX_FILE_CACHE_ENTRIES {
				let bytes: Arc<[u8]> = Arc::from(vec![idx as u8; 8].into_boxed_slice());
				keep_alive.push(Arc::clone(&bytes));
				cache.insert(
					format!("pinned-{idx}"),
					CachedBlob {
						len: 8,
						modified: None,
						bytes,
					},
				);
			}
		}

		let probe = "__eviction_probe_pinned__".to_string();
		let cargo = WORKSPACE_ROOT.join("Cargo.toml");
		let meta = fs::metadata(&cargo).unwrap();
		assert!(mgr.read_cached_blob(&probe, &cargo, &meta, true).is_some());

		let cache = mgr.file_cache.lock().unwrap();
		assert!(
			cache.len() <= MAX_FILE_CACHE_ENTRIES / 2 + 1,
			"expected half eviction, got {}",
			cache.len()
		);
		assert!(
			cache.len() > 1,
			"entire cache was cleared instead of halved"
		);
		assert!(cache.contains_key(&probe));
	}
}
