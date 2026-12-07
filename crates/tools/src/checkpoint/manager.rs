//! The `CheckpointManager` impl: its constructor and the blob cache the save and restore
//! paths share. Capturing and restoring a workspace live in [`snapshot`], listing, diffing
//! and provenance in [`queries`], and the tests beside them under `tests`.

mod queries;
mod snapshot;
#[cfg(test)]
mod tests;

use std::{
	collections::HashMap,
	fs,
	path::Path,
	sync::{Arc, Mutex},
};

use super::{
	CachedBlob, CheckpointManager, MAX_CHECKPOINT_FILE_BYTES, MAX_FILE_CACHE_ENTRIES,
};
use crate::workspace::{has_nul_byte, is_isolated_worktree, workspace_root};

impl Default for CheckpointManager {
	fn default() -> Self {
		Self::new()
	}
}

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
}
