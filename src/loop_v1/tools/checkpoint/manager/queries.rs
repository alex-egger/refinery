//! Listing, diffing, and the source provenance of a checkpoint, and the bounded lookups the
//! tool's actions are answered from.

use std::fs;

use rig::tool::ToolExecutionError;

use super::super::collect::collect_added_files_since;
use super::super::{
	AddedFilesSince, CheckpointFilesMap, CheckpointListEntry, CheckpointManager,
	CheckpointProvenance,
};
use crate::loop_v1::build_info::{compare_source_revisions, source_revision_at};
use crate::loop_v1::tools::workspace::workspace_root;

impl CheckpointManager {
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
