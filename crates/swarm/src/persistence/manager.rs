//! Durable manager, health reporting, and public initialization entry points.

use std::{
	path::{Path, PathBuf},
	sync::{
		Mutex, MutexGuard,
		atomic::{AtomicU64, Ordering},
	},
};

use serde::Serialize;

use crate::convoy::{ConvoyTaskStatus, MAX_RECORDED_GROUPS, ProcessGroupRecord};
use refinery_base::Error;
use refinery_base::paths::CanonicalizeExt;
use refinery_tools::process_tree::SpawnGroup;

use super::{
	lock::{LOCK_FILE_NAME, RepoLock, acquire_repo_lock},
	recovery::{count_status, end_orphaned_groups, repair_counters, requeue_running_tasks},
	schema::{
		ConvoyStore, SNAPSHOT_FILE_NAME, SNAPSHOT_VERSION, SnapshotFile, load_snapshot,
		write_snapshot_atomic,
	},
};

/// Concise startup report shown in the TUI and returned by the `health` orchestration action.
#[derive(Debug, Clone, Default, Serialize)]
pub struct RecoveryReport {
	pub(crate) durable: bool,
	pub(crate) path: Option<String>,
	pub(crate) version: u32,
	pub fresh: bool,
	pub(crate) convoys: usize,
	pub(crate) escalations: usize,
	pub(crate) requeued_running: usize,
	pub(crate) counters_repaired: bool,
	/// Process groups a killed run's workers left behind, ended at this start.
	pub(crate) ended_process_groups: usize,
	pub(crate) pending: usize,
	pub(crate) ready_for_refinery: usize,
	pub(crate) completed: usize,
	pub(crate) escalated: usize,
	pub(crate) failed: usize,
	/// Why this session runs without its convoy state: persistence could not be set up — the
	/// lock is held by another harness process, or the snapshot cannot be read — and the
	/// session was degraded instead of refused. The reason names the file. `None` when the
	/// session is not degraded.
	pub degraded: Option<String>,
}

impl RecoveryReport {
	/// Short, actionable lines for permanent TUI scrollback.
	pub fn tui_lines(&self) -> Vec<String> {
		if let Some(reason) = &self.degraded {
			return vec![
				"Convoys, worktrees and the Refinery are off for this session: the convoy state \
				 could not be opened."
					.to_string(),
				reason.clone(),
				"Nothing was written to the snapshot or the lock; the chat, the memory and every \
				 tool that needs no convoy state keep working."
					.to_string(),
			];
		}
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
		if self.ended_process_groups > 0 {
			lines.push(format!(
				"Ended {} process group(s) that a killed run's workers left behind.",
				self.ended_process_groups
			));
		}
		lines.push(
			"Next: `swarm_orchestrate(action:\"list\")` to review · `action:\"dispatch\", convoy_id:\"...\"` to launch · `action:\"refinery\"` to merge. Nothing was auto-dispatched or auto-refined."
				.to_string(),
		);
		lines
	}

	/// No convoys, nothing requeued, nothing repaired, no group ended: the report has nothing
	/// to say beyond that, so the TUI does not spend a block on it. A degraded session always
	/// has something to say: why the convoy state is missing.
	pub fn is_quiet(&self) -> bool {
		self.degraded.is_none()
			&& self.convoys == 0
			&& self.escalations == 0
			&& self.requeued_running == 0
			&& self.ended_process_groups == 0
			&& !self.counters_repaired
	}
}

/// What a not-durable answer says of the parts it cannot see: they live in the repository's
/// convoy state and are skipped. The report runs everywhere; this is how it says which parts
/// need a repository.
const WITHOUT_THE_REPOSITORY: &str = "convoy state is memory-only: the durable snapshot and its lock live in the repository's git directory, and the parts of the state that depend on them are skipped here";

/// Explicit durability status; never hides memory-only operation or a failed write.
#[derive(Debug, Clone, Serialize)]
pub struct PersistenceHealth {
	pub(crate) durable: bool,
	pub(crate) path: Option<String>,
	pub(crate) version: u32,
	pub(crate) writes: u64,
	pub(crate) failures: u64,
	pub(crate) last_error: Option<String>,
	/// Said only when `durable` is false: which parts of the state need the repository and
	/// are skipped in this answer.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub(crate) note: Option<String>,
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
pub fn initialize_from_workspace() -> Result<RecoveryReport, Error> {
	let layout =
		crate::worktree::resolve_repo_layout(&refinery_tools::workspace::WORKSPACE_ROOT)
			.map_err(|e| {
				format!("cannot resolve Git repository for Convoy persistence: {e}")
			})?;
	initialize(&layout.git_common_dir)
}

/// The report of a session that starts without its convoy state. The reason says what could
/// not be set up and names the file; the attempt failed before the snapshot was read and no
/// manager was installed, so nothing was written.
pub fn degraded_report(reason: String) -> RecoveryReport {
	RecoveryReport {
		version: SNAPSHOT_VERSION,
		degraded: Some(reason),
		..RecoveryReport::default()
	}
}

/// Initialize for this repository, or degrade the session when that fails. An interactive
/// session has somebody to tell: it runs without convoys, worktrees and the Refinery — the
/// way it would outside a repository — and its report carries the reason, which names the
/// lock file or the snapshot and the error. Nothing was written to either. An unattended run
/// has nobody to tell, so it refuses through [`initialize`] instead and never calls this.
pub fn initialize_or_degrade(git_common_dir: &Path) -> RecoveryReport {
	match initialize(git_common_dir) {
		Ok(report) => report,
		Err(error) => {
			degrade_session(format!("the convoy state could not be opened: {error}"))
		}
	}
}

/// [`initialize_or_degrade`] for the active workspace, for the interactive boot.
pub fn initialize_from_workspace_degraded() -> RecoveryReport {
	match crate::worktree::resolve_repo_layout(&refinery_tools::workspace::WORKSPACE_ROOT) {
		Ok(layout) => initialize_or_degrade(&layout.git_common_dir),
		Err(error) => degrade_session(format!(
			"the convoy state could not be opened: cannot resolve Git repository for Convoy \
			 persistence: {error}"
		)),
	}
}

/// Mark the session degraded, tell the gate that withholds the repository-backed tools, and
/// return the report that carries the reason.
fn degrade_session(reason: String) -> RecoveryReport {
	refinery_tools::workspace::repo::degrade_session(reason.clone());
	degraded_report(reason)
}

/// What a worker's spawn guard reports: a group its tool started, recorded with the convoy
/// task the context named, so the restart after a kill knows what to end. The newest record
/// wins when the cap is reached. A task the store has lost is recorded nowhere, and nothing
/// of the spawn is held against it.
fn record_worker_group(convoy_id: &str, task_id: &str, attempt: u64, group: &SpawnGroup) {
	let recorded_at_secs = std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.map(|since| since.as_secs())
		.unwrap_or(0);
	let record = ProcessGroupRecord {
		boot_id: group.boot_id.clone(),
		pgid: group.pgid,
		leader_start_ticks: group.leader_start_ticks,
		session_pid: group.session_pid,
		session_start_ticks: group.session_start_ticks,
		recorded_at_secs,
	};
	// Fenced against the attempt the worker runs: a spawn a stale generation reported is
	// recorded nowhere, and its guard still ends it when the worker is cancelled.
	let _ = crate::convoy::update_current_convoy_task(convoy_id, task_id, attempt, |task| {
		task.process_groups.push(record);
		let overflow = task
			.process_groups
			.len()
			.saturating_sub(MAX_RECORDED_GROUPS);
		if overflow > 0 {
			task.process_groups.drain(..overflow);
		}
	});
}

/// Acquire the repo lock, load and validate the snapshot, recover Running tasks, and install the
/// durable store. A corrupt/unsupported snapshot or a held lock fails startup without writing.
pub(crate) fn initialize(git_common_dir: &Path) -> Result<RecoveryReport, Error> {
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
			)
			.into())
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
	// The groups a killed run's workers left behind are ended here, before anything else can
	// look at the state, and their stale records leave the snapshot.
	let groups = end_orphaned_groups(&mut store);
	let counters_repaired = repair_counters(&mut store);
	let requeued_running = requeue_running_tasks(&mut store);
	let report = RecoveryReport {
		durable: true,
		path: Some(snapshot_path.display().to_string()),
		version: SNAPSHOT_VERSION,
		fresh,
		degraded: None,
		convoys: store.convoys.len(),
		escalations: store.escalations.len(),
		requeued_running,
		counters_repaired,
		ended_process_groups: groups.ended,
		pending: count_status(&store, ConvoyTaskStatus::Pending),
		ready_for_refinery: count_status(&store, ConvoyTaskStatus::ReadyForRefinery),
		completed: count_status(&store, ConvoyTaskStatus::Completed),
		escalated: count_status(&store, ConvoyTaskStatus::Escalated),
		failed: count_status(&store, ConvoyTaskStatus::Failed),
	};

	// Establish the file on first boot and persist recovery changes. Never auto-dispatch here.
	if fresh || requeued_running > 0 || counters_repaired || groups.cleared > 0 {
		write_snapshot_atomic(&snapshot_path, &SnapshotFile::from(&store))?;
	}

	// From here on, a group a worker's tool starts is recorded with its task, so the restart
	// after a kill knows what to end. Only a durable store installs a recorder: a memory-only
	// one has nothing to survive.
	refinery_tools::process_tree::install_group_recorder(record_worker_group);
	crate::convoy::state::install_durable_store(store);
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

/// Probe used to decide whether convoy writes are durable. Unit tests replace the store it
/// reads with a thread-local one, so persistence tests do not affect unrelated tests.
#[cfg(not(test))]
pub(crate) fn is_initialized() -> bool {
	with_manager(|_| ()).is_some()
}

/// Current health (including sticky persistence errors) for orchestration results.
pub fn health() -> PersistenceHealth {
	let durable = crate::convoy::state::durable_active();
	let note = (!durable).then(|| WITHOUT_THE_REPOSITORY.to_string());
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
		note: note.clone(),
	})
	.unwrap_or(PersistenceHealth {
		durable,
		path: None,
		version: SNAPSHOT_VERSION,
		writes: 0,
		failures: 0,
		last_error: None,
		note,
	})
}

/// Sticky write error, if any, for TUI warnings.
pub fn health_error() -> Option<String> {
	health().last_error
}

/// Persist a candidate state. Called only from the convoy write guard.
///
/// On failure the candidate is *not* installed and the error is recorded for health reporting.
pub fn persist_snapshot(store: &ConvoyStore) -> Result<(), Error> {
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
			record_failure(error.clone().to_string());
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
	crate::convoy::state::clear_durable_for_tests();
}
