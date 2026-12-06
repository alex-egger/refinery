//! Capturing the workspace into a checkpoint, and restoring a checkpoint over the workspace.

use std::{collections::HashMap, fs, sync::Arc};

use rig::tool::ToolExecutionError;

use super::super::collect::collect_workspace_files;
use super::super::{
	CachedBlob, CheckpointManager, MAX_CHECKPOINT_FILE_BYTES, MAX_CHECKPOINT_TOTAL_BYTES,
	MAX_SAVED_CHECKPOINTS, WorkspaceCheckpoint,
};
use crate::loop_v1::build_info::source_revision_from_captured;
use crate::loop_v1::tools::workspace::{
	active_task_scope, active_verify_tracker, atomic_write_file, display_relative,
	ensure_workspace_write_allowed, has_nul_byte, is_secret_path, read_bounded_bytes,
	resolve_workspace_write_path, workspace_root,
};

impl CheckpointManager {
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
}
