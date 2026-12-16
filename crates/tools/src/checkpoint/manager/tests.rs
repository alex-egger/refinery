//! Tests for the checkpoint manager: provenance, restore, the ring of checkpoints, and the
//! blob cache.

use super::super::{
	CheckpointFilesMap, CheckpointProvenance, MAX_SAVED_CHECKPOINTS, WorkspaceCheckpoint,
};
use super::*;
use crate::workspace::{
	SwarmTaskContext, WORKSPACE_ROOT, active_verify_tracker, with_task_workspace,
};
use refinery_base::build_info::compare_source_revisions;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::SystemTime;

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
	std::fs::create_dir_all(root.join("crates/base")).unwrap();
	std::fs::write(root.join("crates/base/build.rs"), "fn main() {}\n").unwrap();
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
			let exact = refinery_base::build_info::source_revision_at(&root).unwrap();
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
			let restored = refinery_base::build_info::source_revision_at(&root);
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

/// A whole snapshot of a tree of known shape: every file of it, the secret file left out, one
/// buffer shared by two snapshots of an unchanged file, and a ring that keeps its size with the
/// turn's own checkpoint in it. The tree is made here: a snapshot of the real checkout would be
/// whole or not with whatever that checkout held, and would crawl every build folder in it.
#[tokio::test]
async fn checkpoint_full_snapshot_reuses_arc_buffers_and_bounds_ring() {
	let root = temp_package("full-snapshot");
	let cleanup_root = root.clone();
	fs::write(
		root.join(".env.toml"),
		"personal = \"sk-is-not-captured\"\n",
	)
	.unwrap();
	with_task_workspace(
		SwarmTaskContext::new_root(0, 1).with_worktree(root.clone()),
		async move {
			let mgr = CheckpointManager::new();

			let cp1 = mgr.save(Some("auto:last-turn"), None, None).unwrap();
			let cp2 = mgr.save(Some("second-cp"), None, None).unwrap();
			assert!(cp1.is_full);
			assert!(cp2.is_full);
			for file in ["Cargo.toml", "src/lib.rs", "crates/base/build.rs"] {
				assert!(
					cp1.files.contains_key(file),
					"{file} is not in the snapshot: {:?}",
					cp1.files.keys().collect::<Vec<_>>()
				);
			}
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
		},
	)
	.await;
	let _ = fs::remove_dir_all(cleanup_root);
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
