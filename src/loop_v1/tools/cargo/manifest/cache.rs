//! Bounded in-memory + persistent verification cache (`verify_cache.json`) and the per-key
//! async coalescing gate.

use std::{
	collections::{HashMap, VecDeque},
	fs::{self, OpenOptions},
	io::Write,
	path::{Path, PathBuf},
	sync::{
		Arc, LazyLock, Mutex,
		atomic::{AtomicU64, Ordering},
	},
	time::{SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};

use super::{
	VERIFY_CACHE_SCHEMA_VERSION, VerifyCacheKey, VerifyManifest, WorkspaceVerifySnapshot,
};

const PERSISTENT_CACHE_REL_DIR: &str = "loop";
const PERSISTENT_CACHE_FILE_NAME: &str = "verify_cache.json";
const DEFAULT_MAX_MEMORY_ENTRIES: usize = 64;
const DEFAULT_MAX_PERSISTENT_ENTRIES: usize = 32;
const MAX_PERSISTENT_CACHE_BYTES: u64 = 2 * 1024 * 1024;
const MAX_INFLIGHT_GATES: usize = 128;

static PERSIST_TMP_SEQ: AtomicU64 = AtomicU64::new(1);

// ── Bounded In-Memory + Persistent Cache & Per-Key Async Coalescing Gate ─────

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct PersistentVerifyCacheFile {
	version: u32,
	#[serde(default)]
	entries: Vec<VerifyManifest>,
}

pub(crate) struct VerifyScheduler {
	memory: Mutex<VecDeque<VerifyManifest>>,
	persist_lock: Mutex<()>,
	inflight: Mutex<HashMap<VerifyCacheKey, Arc<tokio::sync::Mutex<()>>>>,
	max_memory_entries: usize,
	max_persistent_entries: usize,
	persistent_path_override: Option<PathBuf>,
}

impl Default for VerifyScheduler {
	fn default() -> Self {
		Self::new()
	}
}

impl VerifyScheduler {
	pub(crate) fn new() -> Self {
		Self {
			memory: Mutex::new(VecDeque::new()),
			persist_lock: Mutex::new(()),
			inflight: Mutex::new(HashMap::new()),
			max_memory_entries: DEFAULT_MAX_MEMORY_ENTRIES,
			max_persistent_entries: DEFAULT_MAX_PERSISTENT_ENTRIES,
			persistent_path_override: None,
		}
	}

	#[cfg(test)]
	pub(crate) fn with_limits_and_path(
		max_memory_entries: usize,
		max_persistent_entries: usize,
		persistent_path: Option<PathBuf>,
	) -> Self {
		Self {
			memory: Mutex::new(VecDeque::new()),
			persist_lock: Mutex::new(()),
			inflight: Mutex::new(HashMap::new()),
			max_memory_entries: max_memory_entries.max(1),
			max_persistent_entries: max_persistent_entries.max(1),
			persistent_path_override: persistent_path,
		}
	}

	#[cfg(test)]
	pub(crate) fn clear_memory(&self) {
		let mut guard = self.memory.lock().unwrap_or_else(|e| e.into_inner());
		guard.clear();
	}

	#[cfg(test)]
	pub(crate) fn memory_len(&self) -> usize {
		let guard = self.memory.lock().unwrap_or_else(|e| e.into_inner());
		guard.len()
	}

	/// Return the per-key async coalescing gate for `key`.
	pub(crate) fn gate_for(&self, key: &VerifyCacheKey) -> Arc<tokio::sync::Mutex<()>> {
		let mut guard = self.inflight.lock().unwrap_or_else(|e| e.into_inner());
		if let Some(existing) = guard.get(key) {
			return Arc::clone(existing);
		}
		if guard.len() >= MAX_INFLIGHT_GATES {
			guard.retain(|_, mutex| Arc::strong_count(mutex) > 1);
		}
		let gate = Arc::new(tokio::sync::Mutex::new(()));
		guard.insert(key.clone(), Arc::clone(&gate));
		gate
	}

	pub(crate) fn persistent_cache_path(
		&self,
		snapshot: &WorkspaceVerifySnapshot,
	) -> Option<PathBuf> {
		if let Some(custom) = &self.persistent_path_override {
			return Some(custom.clone());
		}
		let git_dir = snapshot.git_common_dir.as_ref()?;
		Some(
			git_dir
				.join(PERSISTENT_CACHE_REL_DIR)
				.join(PERSISTENT_CACHE_FILE_NAME),
		)
	}

	/// Lookup a cached manifest matching `key` from memory first, then persistent storage.
	pub(crate) fn lookup(
		&self,
		key: &VerifyCacheKey,
		snapshot: &WorkspaceVerifySnapshot,
	) -> Option<VerifyManifest> {
		if !key.is_cacheable() {
			return None;
		}
		{
			let mut mem = self.memory.lock().unwrap_or_else(|e| e.into_inner());
			if let Some(idx) = mem.iter().position(|m| &m.key == key) {
				let found = mem.remove(idx)?;
				if found.schema_version == VERIFY_CACHE_SCHEMA_VERSION
					&& found.key.is_cacheable()
				{
					mem.push_back(found.clone());
					return Some(found);
				}
			}
		}

		let disk_path = self.persistent_cache_path(snapshot)?;
		let loaded = {
			let _guard = self.persist_lock.lock().unwrap_or_else(|e| e.into_inner());
			load_persistent_entries(&disk_path)
		};
		let found = loaded.into_iter().rfind(|m| &m.key == key)?;
		self.insert_memory_only(found.clone());
		Some(found)
	}

	fn insert_memory_only(&self, manifest: VerifyManifest) {
		if !manifest.key.is_cacheable()
			|| manifest.schema_version != VERIFY_CACHE_SCHEMA_VERSION
		{
			return;
		}
		let mut mem = self.memory.lock().unwrap_or_else(|e| e.into_inner());
		mem.retain(|m| m.key != manifest.key);
		while mem.len() >= self.max_memory_entries {
			mem.pop_front();
		}
		mem.push_back(manifest);
	}

	/// Record a successful full-suite `VerifyManifest` into memory and persistent storage.
	pub(crate) fn store(&self, manifest: VerifyManifest, snapshot: &WorkspaceVerifySnapshot) {
		if !manifest.key.is_cacheable()
			|| manifest.schema_version != VERIFY_CACHE_SCHEMA_VERSION
		{
			return;
		}
		self.insert_memory_only(manifest.clone());

		if let Some(disk_path) = self.persistent_cache_path(snapshot) {
			let _guard = self.persist_lock.lock().unwrap_or_else(|e| e.into_inner());
			let _ = store_persistent_entry(&disk_path, manifest, self.max_persistent_entries);
		}
	}
}

pub(crate) fn now_unix_ms() -> u64 {
	SystemTime::now()
		.duration_since(UNIX_EPOCH)
		.map(|d| d.as_millis() as u64)
		.unwrap_or(0)
}

/// Load valid entries from `path`, tolerating missing, oversized, non-regular, or corrupt files.
fn load_persistent_entries(path: &Path) -> Vec<VerifyManifest> {
	let Ok(meta) = fs::symlink_metadata(path) else {
		return Vec::new();
	};
	if !meta.file_type().is_file() || meta.len() > MAX_PERSISTENT_CACHE_BYTES {
		return Vec::new();
	}
	let Ok(bytes) = fs::read(path) else {
		return Vec::new();
	};
	if bytes.len() as u64 > MAX_PERSISTENT_CACHE_BYTES {
		return Vec::new();
	}
	let Ok(parsed) = serde_json::from_slice::<PersistentVerifyCacheFile>(&bytes) else {
		return Vec::new();
	};
	if parsed.version != VERIFY_CACHE_SCHEMA_VERSION {
		return Vec::new();
	}
	parsed
		.entries
		.into_iter()
		.filter(|m| m.schema_version == VERIFY_CACHE_SCHEMA_VERSION && m.key.is_cacheable())
		.collect()
}

/// Atomically persist `manifest` into `path` via sibling temp file + `sync_all` + `rename`.
fn store_persistent_entry(
	path: &Path,
	manifest: VerifyManifest,
	max_entries: usize,
) -> std::io::Result<()> {
	if let Ok(meta) = fs::symlink_metadata(path)
		&& !meta.file_type().is_file()
	{
		return Ok(());
	}
	let Some(parent) = path.parent() else {
		return Ok(());
	};
	fs::create_dir_all(parent)?;

	let mut entries = load_persistent_entries(path);
	entries.retain(|m| m.key != manifest.key);
	entries.push(manifest);
	if entries.len() > max_entries {
		let drop_count = entries.len() - max_entries;
		entries.drain(..drop_count);
	}

	let envelope = PersistentVerifyCacheFile {
		version: VERIFY_CACHE_SCHEMA_VERSION,
		entries,
	};
	let payload = serde_json::to_vec_pretty(&envelope).map_err(std::io::Error::other)?;

	let seq = PERSIST_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
	let base_name = path
		.file_name()
		.and_then(|n| n.to_str())
		.unwrap_or(PERSISTENT_CACHE_FILE_NAME);
	let tmp_path = parent.join(format!(".{base_name}.tmp-{}-{seq}", std::process::id()));

	let write_res = (|| -> std::io::Result<()> {
		let mut file = OpenOptions::new()
			.write(true)
			.create_new(true)
			.open(&tmp_path)?;
		file.write_all(&payload)?;
		file.flush()?;
		let _ = file.sync_all();
		drop(file);
		fs::rename(&tmp_path, path)
	})();

	if let Err(e) = write_res {
		let _ = fs::remove_file(&tmp_path);
		return Err(e);
	}
	Ok(())
}

pub(crate) static GLOBAL_VERIFY_SCHEDULER: LazyLock<VerifyScheduler> =
	LazyLock::new(VerifyScheduler::new);
