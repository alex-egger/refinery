//! Durable manager, health reporting, and public initialization entry points.

use std::{
	path::{Path, PathBuf},
	sync::{
		Mutex, MutexGuard,
		atomic::{AtomicU64, Ordering},
	},
};

use serde::Serialize;

use crate::loop_v1::paths::CanonicalizeExt;
use crate::loop_v1::swarm::convoy::ConvoyTaskStatus;

use super::{
	lock::{LOCK_FILE_NAME, RepoLock, acquire_repo_lock},
	recovery::{count_status, repair_counters, requeue_running_tasks},
	schema::{
		ConvoyStore, SNAPSHOT_FILE_NAME, SNAPSHOT_VERSION, SnapshotFile, load_snapshot,
		write_snapshot_atomic,
	},
};

/// Concise startup report shown in the TUI and returned by the `health` orchestration action.
#[derive(Debug, Clone, Default, Serialize)]
pub(crate) struct RecoveryReport {
	pub(crate) durable: bool,
	pub(crate) path: Option<String>,
	pub(crate) version: u32,
	pub(crate) fresh: bool,
	pub(crate) convoys: usize,
	pub(crate) escalations: usize,
	pub(crate) requeued_running: usize,
	pub(crate) counters_repaired: bool,
	pub(crate) pending: usize,
	pub(crate) ready_for_refinery: usize,
	pub(crate) completed: usize,
	pub(crate) escalated: usize,
	pub(crate) failed: usize,
}

impl RecoveryReport {
	/// Short, actionable lines for permanent TUI scrollback.
	pub(crate) fn tui_lines(&self) -> Vec<String> {
		let mut lines = vec![format!(
			"Convoy state: durable v{} at `{}` · convoys {} · escalations {} · requeued running {} · pending {} · ready_for_refinery {} · completed {} · escalated {} · failed {}",
			self.version,
			self.path.as_deref().unwrap_or("(unknown)"),
			self.convoys,
			self.escalations,
			self.requeued_running,
			self.pending,
			self.ready_for_refinery,
			self.completed,
			self.escalated,
			self.failed
		)];
		if self.fresh {
			lines.push("Fresh snapshot created; no prior Convoy state was found.".to_string());
		}
		if self.counters_repaired {
			lines.push("ID counters advanced past existing IDs to avoid reuse.".to_string());
		}
		lines.push(
			"Next: `swarm_orchestrate(action:\"list\")` to review · `action:\"dispatch\", convoy_id:\"...\"` to launch · `action:\"refinery\"` to merge. Nothing was auto-dispatched or auto-refined."
				.to_string(),
		);
		lines
	}

	/// No convoys, nothing requeued, nothing repaired: the report has nothing to say beyond
	/// that, so the TUI does not spend a block on it.
	pub(crate) fn is_quiet(&self) -> bool {
		self.convoys == 0
			&& self.escalations == 0
			&& self.requeued_running == 0
			&& !self.counters_repaired
	}
}

/// Explicit durability status; never hides memory-only operation or a failed write.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct PersistenceHealth {
	pub(crate) durable: bool,
	pub(crate) path: Option<String>,
	pub(crate) version: u32,
	pub(crate) writes: u64,
	pub(crate) failures: u64,
	pub(crate) last_error: Option<String>,
}

impl PersistenceHealth {
	pub(crate) fn line(&self) -> String {
		if let Some(error) = &self.last_error {
			return format!(
				"[convoy persistence: FAILED {} write(s); last error: {error}]",
				self.failures
			);
		}
		if self.durable {
			format!(
				"[convoy persistence: durable v{} at `{}`; {} successful write(s)]",
				self.version,
				self.path.as_deref().unwrap_or("(unknown)"),
				self.writes
			)
		} else {
			"[convoy persistence: MEMORY-ONLY — not durable; start via AgentLoop::from_env]"
				.to_string()
		}
	}
}

struct Manager {
	_lock: RepoLock,
	root: PathBuf,
	path: PathBuf,
	report: RecoveryReport,
	last_error: Mutex<Option<String>>,
	writes: AtomicU64,
	failures: AtomicU64,
}

static MANAGER: Mutex<Option<Manager>> = Mutex::new(None);

fn manager_lock() -> MutexGuard<'static, Option<Manager>> {
	MANAGER.lock().unwrap_or_else(|e| e.into_inner())
}

fn with_manager<T>(f: impl FnOnce(&Manager) -> T) -> Option<T> {
	let guard = manager_lock();
	guard.as_ref().map(f)
}

/// Initialize from the active workspace's resolved Git common directory.
///
/// Called at `AgentLoop::from_env` before any worker can be launched.
pub(crate) fn initialize_from_workspace() -> Result<RecoveryReport, String> {
	let layout = crate::loop_v1::swarm::worktree::resolve_repo_layout(
		&crate::loop_v1::tools::workspace::WORKSPACE_ROOT,
	)
	.map_err(|e| format!("cannot resolve Git repository for Convoy persistence: {e}"))?;
	initialize(&layout.git_common_dir)
}

/// Acquire the repo lock, load and validate the snapshot, recover Running tasks, and install the
/// durable store. A corrupt/unsupported snapshot or a held lock fails startup without writing.
pub(crate) fn initialize(git_common_dir: &Path) -> Result<RecoveryReport, String> {
	let root = git_common_dir
		.canonicalize_plain()
		.unwrap_or_else(|_| git_common_dir.to_path_buf());
	let mut guard = manager_lock();
	if let Some(manager) = guard.as_ref() {
		return if manager.root == root {
			Ok(manager.report.clone())
		} else {
			Err(format!(
				"Convoy persistence already bound to `{}`; cannot rebind to `{}` in this process",
				manager.path.display(),
				root.join("loop").join(SNAPSHOT_FILE_NAME).display()
			))
		};
	}

	let loop_dir = root.join("loop");
	let snapshot_path = loop_dir.join(SNAPSHOT_FILE_NAME);
	let lock_path = loop_dir.join(LOCK_FILE_NAME);
	let lock = acquire_repo_lock(&lock_path)?;

	let (mut store, fresh) = match load_snapshot(&snapshot_path)? {
		Some(snapshot) => (ConvoyStore::from(snapshot), false),
		None => (
			ConvoyStore {
				next_convoy_num: 1,
				next_escalation_id: 1,
				..ConvoyStore::default()
			},
			true,
		),
	};
	let counters_repaired = repair_counters(&mut store);
	let requeued_running = requeue_running_tasks(&mut store);
	let report = RecoveryReport {
		durable: true,
		path: Some(snapshot_path.display().to_string()),
		version: SNAPSHOT_VERSION,
		fresh,
		convoys: store.convoys.len(),
		escalations: store.escalations.len(),
		requeued_running,
		counters_repaired,
		pending: count_status(&store, ConvoyTaskStatus::Pending),
		ready_for_refinery: count_status(&store, ConvoyTaskStatus::ReadyForRefinery),
		completed: count_status(&store, ConvoyTaskStatus::Completed),
		escalated: count_status(&store, ConvoyTaskStatus::Escalated),
		failed: count_status(&store, ConvoyTaskStatus::Failed),
	};

	// Establish the file on first boot and persist recovery changes. Never auto-dispatch here.
	if fresh || requeued_running > 0 || counters_repaired {
		write_snapshot_atomic(&snapshot_path, &SnapshotFile::from(&store))?;
	}

	crate::loop_v1::swarm::convoy::state::install_durable_store(store);
	*guard = Some(Manager {
		_lock: lock,
		root,
		path: snapshot_path,
		report: report.clone(),
		last_error: Mutex::new(None),
		writes: AtomicU64::new(0),
		failures: AtomicU64::new(0),
	});
	Ok(report)
}

/// Production probe used to decide whether convoy writes are durable.
/// Unit tests replace this with a thread-local switch so persistence tests do not affect
/// unrelated tests, hence the function is intentionally unused in test builds.
#[cfg_attr(test, allow(dead_code))]
pub(crate) fn is_initialized() -> bool {
	with_manager(|_| ()).is_some()
}

/// Current health (including sticky persistence errors) for orchestration results.
pub(crate) fn health() -> PersistenceHealth {
	let durable = crate::loop_v1::swarm::convoy::state::durable_active();
	with_manager(|manager| PersistenceHealth {
		durable,
		path: Some(manager.path.display().to_string()),
		version: SNAPSHOT_VERSION,
		writes: manager.writes.load(Ordering::Relaxed),
		failures: manager.failures.load(Ordering::Relaxed),
		last_error: manager
			.last_error
			.lock()
			.unwrap_or_else(|e| e.into_inner())
			.clone(),
	})
	.unwrap_or(PersistenceHealth {
		durable,
		path: None,
		version: SNAPSHOT_VERSION,
		writes: 0,
		failures: 0,
		last_error: None,
	})
}

/// Sticky write error, if any, for TUI warnings.
pub(crate) fn health_error() -> Option<String> {
	health().last_error
}

/// Persist a candidate state. Called only from the convoy write guard.
///
/// On failure the candidate is *not* installed and the error is recorded for health reporting.
pub(crate) fn persist_snapshot(store: &ConvoyStore) -> Result<(), String> {
	let path = with_manager(|manager| manager.path.clone()).ok_or_else(|| {
		"convoy persistence is not initialized (memory-only state)".to_string()
	})?;
	match write_snapshot_atomic(&path, &SnapshotFile::from(store)) {
		Ok(()) => {
			with_manager(|manager| {
				manager.writes.fetch_add(1, Ordering::Relaxed);
			});
			Ok(())
		}
		Err(error) => {
			record_failure(error.clone());
			Err(error)
		}
	}
}

fn record_failure(error: String) {
	with_manager(|manager| {
		manager.failures.fetch_add(1, Ordering::Relaxed);
		*manager.last_error.lock().unwrap_or_else(|e| e.into_inner()) = Some(error);
	});
}

#[cfg(test)]
pub(crate) fn reset_for_tests() {
	let mut guard = manager_lock();
	*guard = None;
	crate::loop_v1::swarm::convoy::state::clear_durable_for_tests();
}
