//! Workspace path sandboxing, glob compilation, and build verification tracking.
//!
//! Submodules:
//! - [`anchors`]: Zero-allocation `LineHash`, `LineAnchor`, drift relocation, and line splitting.

mod anchors;

pub(crate) use anchors::*;

use std::{
	collections::{BTreeSet, HashMap},
	env, fs,
	io::{Read, Write},
	path::{Component, Path, PathBuf},
	sync::{
		Arc, LazyLock, Mutex,
		atomic::{AtomicU64, Ordering},
	},
};

use regex::{Regex, RegexBuilder};
use rig::tool::ToolExecutionError;

use crate::loop_v1::build_info::{SourceRevision, source_revision_at};
use crate::loop_v1::paths::CanonicalizeExt;
use crate::loop_v1::session::current_session_workspace;
use crate::loop_v1::swarm::contract::AutonomyEnvelope;
pub(crate) use crate::loop_v1::swarm::worktree::TaskScope;

/// Directory names skipped by default in recursive directory listings, checkpoints, and `grep`.
pub(crate) const IGNORED_DIRS: &[&str] = &[
	".git",
	"target",
	"node_modules",
	".direnv",
	".cargo",
	".venv",
	"venv",
	"__pycache__",
	".pytest_cache",
	".mypy_cache",
	".ruff_cache",
	".next",
	".nuxt",
	".turbo",
	".svelte-kit",
	".parcel-cache",
	".cache",
	"dist",
	".loop",
	".loop-worktrees",
	".terraform",
	"coverage",
];

/// Hard per-file byte limit (8 MiB) for interactive read/search/edit tools to prevent RAM spikes.
pub(crate) const MAX_TOOL_FILE_BYTES: u64 = 8 * 1024 * 1024;

/// Maximum prefix inspected for NUL bytes when filtering binary files.
const BINARY_SNIFF_BYTES: usize = 8 * 1024;

/// 64-bit FNV-1a checksum (stable, std-only, good enough for fingerprints/revisions).
///
/// Optimistic-concurrency identity only — not cryptographic security.
#[inline]
pub(crate) fn fnv1a64(bytes: &[u8]) -> u64 {
	let mut h: u64 = 0xcbf2_9ce4_8422_2325;
	for &b in bytes {
		h ^= u64::from(b);
		h = h.wrapping_mul(0x0000_0100_0000_01b3);
	}
	h
}

/// Fixed-width (16 lowercase hex digits) per-file revision from full content bytes.
///
/// Callers must hash the *already-read* full bounded content; no extra disk reads or Git.
pub(crate) fn content_revision(content: &str) -> String {
	format!("{:016x}", fnv1a64(content.as_bytes()))
}

static ATOMIC_TMP_COUNTER: AtomicU64 = AtomicU64::new(1);
/// Canonical root directory of the active workspace, captured on first tool access.
pub(crate) static WORKSPACE_ROOT: LazyLock<PathBuf> = LazyLock::new(|| {
	env::current_dir()
		.and_then(|p| p.canonicalize_plain())
		.expect("failed to resolve canonical workspace root")
});

/// Global tracker recording modified Rust/Cargo files awaiting `cargo_check` + `cargo_test`.
pub(crate) static WORKSPACE_VERIFY: LazyLock<Arc<VerificationTracker>> =
	LazyLock::new(|| Arc::new(VerificationTracker::new()));

/// Per-task execution sandbox & N-tier swarm lineage propagated via `tokio::task_local!`.
///
/// When an atomic Polecat (`engineer` or `research`) or sub-orchestrator (`lead` / `rig_lead`)
/// runs inside an isolated Git worktree or nested swarm depth, every workspace tool call on its
/// async task automatically resolves paths and verification state against `root` and `verify`
/// without clobbering the primary workspace or sibling workers.
#[derive(Debug, Clone)]
pub(crate) struct SwarmTaskContext {
	pub root: PathBuf,
	pub verify: Arc<VerificationTracker>,
	pub scope: TaskScope,
	pub depth: usize,
	/// Depth limit fixed at launch; nested delegates inherit it instead of re-reading config.
	pub max_depth: usize,
	/// Frozen launch envelope for this task; descendants inherit this exact policy.
	pub autonomy: Option<AutonomyEnvelope>,
	pub task_id: Option<usize>,
	pub convoy_id: Option<String>,
	pub convoy_task_id: Option<String>,
	pub branch: Option<String>,
	pub tool_policy: Option<crate::loop_v1::swarm::types::tool_exposure::TaskToolPolicy>,
}

impl SwarmTaskContext {
	pub fn new_root(depth: usize, max_depth: usize) -> Self {
		Self {
			root: WORKSPACE_ROOT.clone(),
			verify: WORKSPACE_VERIFY.clone(),
			scope: TaskScope::default(),
			depth,
			max_depth,
			autonomy: None,
			task_id: None,
			convoy_id: None,
			convoy_task_id: None,
			branch: None,
			tool_policy: None,
		}
	}

	pub fn with_worktree(mut self, worktree_crate_root: PathBuf) -> Self {
		let canonical = worktree_crate_root
			.canonicalize_plain()
			.unwrap_or(worktree_crate_root);
		self.root = canonical;
		self.with_fresh_verification()
	}

	/// Attach independent verification state while retaining this host/workspace root.
	pub fn with_fresh_verification(mut self) -> Self {
		self.verify = Arc::new(VerificationTracker::new());
		self
	}

	pub fn with_scope(mut self, scope: TaskScope) -> Self {
		self.scope = scope;
		self
	}

	/// Freeze the launch envelope for this task so nested delegates inherit it verbatim.
	pub fn with_autonomy(mut self, autonomy: AutonomyEnvelope) -> Self {
		self.autonomy = Some(autonomy);
		self
	}
}

tokio::task_local! {
	pub(crate) static TASK_WORKSPACE_CTX: SwarmTaskContext;
}

/// Active canonical workspace root for the calling task (isolated worktree if scoped, else [`WORKSPACE_ROOT`]).
#[inline]
pub(crate) fn workspace_root() -> PathBuf {
	TASK_WORKSPACE_CTX
		.try_with(|ctx| ctx.root.clone())
		.unwrap_or_else(|_| {
			current_session_workspace()
				.map(|ctx| ctx.root)
				.unwrap_or_else(|| WORKSPACE_ROOT.clone())
		})
}

/// Returns `true` when the calling task is executing inside an isolated worktree distinct from [`WORKSPACE_ROOT`].
#[inline]
pub(crate) fn is_isolated_worktree() -> bool {
	TASK_WORKSPACE_CTX
		.try_with(|ctx| ctx.root != *WORKSPACE_ROOT)
		.unwrap_or(false)
}

/// Active [`VerificationTracker`] for the calling task (per-worktree tracker if isolated, else [`WORKSPACE_VERIFY`]).
#[inline]
pub(crate) fn active_verify_tracker() -> Arc<VerificationTracker> {
	TASK_WORKSPACE_CTX
		.try_with(|ctx| ctx.verify.clone())
		.unwrap_or_else(|_| {
			current_session_workspace()
				.map(|ctx| ctx.verify)
				.unwrap_or_else(|| WORKSPACE_VERIFY.clone())
		})
}

/// Snapshot of the calling task's [`SwarmTaskContext`], if executing inside a subagent/swarm scope.
#[inline]
pub(crate) fn current_task_context() -> Option<SwarmTaskContext> {
	TASK_WORKSPACE_CTX.try_with(|ctx| ctx.clone()).ok()
}

/// Active [`TaskScope`] for the calling task, if executing inside a scoped subagent/swarm context.
#[inline]
pub(crate) fn active_task_scope() -> Option<TaskScope> {
	TASK_WORKSPACE_CTX
		.try_with(|ctx| ctx.scope.clone())
		.or_else(|_| current_session_workspace().map(|ctx| ctx.scope).ok_or(()))
		.ok()
}

/// Execute `fut` inside the given [`SwarmTaskContext`] task-local sandbox.
pub(crate) async fn with_task_workspace<F, T>(ctx: SwarmTaskContext, fut: F) -> T
where
	F: std::future::Future<Output = T>,
{
	TASK_WORKSPACE_CTX.scope(ctx, fut).await
}

tokio::task_local! {
	/// Interactive TUI session that originated the current async task, when one is attached.
	///
	/// Kept intentionally separate from [`TASK_WORKSPACE_CTX`]: worktree lineage and interactive
	/// session attribution have independent lifetimes, and legacy callers remain unattributed.
	/// The value is an `Option` so an explicit `None` scope can suppress inheritance from a parent.
	pub(crate) static INTERACTIVE_SESSION: Option<u64>;
}

/// Interactive session that originated the calling task, if it was spawned under a session scope.
#[inline]
pub(crate) fn current_interactive_session() -> Option<u64> {
	INTERACTIVE_SESSION
		.try_with(|session| *session)
		.ok()
		.flatten()
}

/// Execute `fut` with `session` as its interactive origin.
///
/// Callers must propagate the context into spawned work; this helper is retained for
/// focused legacy-attribution tests.
#[cfg(test)]
pub(crate) async fn with_interactive_session<F, T>(session: u64, fut: F) -> T
where
	F: std::future::Future<Output = T>,
{
	INTERACTIVE_SESSION.scope(Some(session), fut).await
}
/// Run `future` with an explicit optional interactive origin, suppressing inherited attribution.
pub(crate) async fn with_optional_interactive_session<F, T>(
	session: Option<u64>,
	future: F,
) -> T
where
	F: std::future::Future<Output = T>,
{
	INTERACTIVE_SESSION.scope(session, future).await
}

/// Synchronous counterpart to [`with_optional_interactive_session`].
pub(crate) fn with_optional_interactive_session_sync<F, R>(session: Option<u64>, f: F) -> R
where
	F: FnOnce() -> R,
{
	INTERACTIVE_SESSION.sync_scope(session, f)
}
#[cfg(test)]
/// Spawn `future` on Tokio with exactly `session` as its interactive origin.
///
/// A `None` session is scoped explicitly: otherwise Tokio would copy a parent task's session
/// into the child, turning a legacy unattributed task into an attributed one.
pub(crate) fn spawn_with_interactive_session<F>(
	session: Option<u64>,
	future: F,
) -> tokio::task::JoinHandle<F::Output>
where
	F: std::future::Future + Send + 'static,
	F::Output: Send + 'static,
{
	tokio::spawn(async move { INTERACTIVE_SESSION.scope(session, future).await })
}

const MAX_CACHED_TARGET_LOCKS: usize = 256;

/// Keyed async lock registry serializing Cargo invocations per canonical effective target
/// directory so independent target directories build concurrently while shared target
/// directories (including worktrees sharing `LOOP_SWARM_TARGET_DIR` or host `target/`)
/// never thrash `.cargo-lock` or interleave pre-flight checks.
static CARGO_TARGET_LOCKS: LazyLock<Mutex<HashMap<PathBuf, Arc<tokio::sync::Mutex<()>>>>> =
	LazyLock::new(|| Mutex::new(HashMap::new()));

/// Canonicalize a target directory path even when trailing segments do not yet exist on disk,
/// ensuring pre-creation and post-creation lookups resolve to the exact same lock key.
pub(crate) fn canonicalize_target_dir_key(path: &Path) -> PathBuf {
	let abs = if path.is_absolute() {
		path.to_path_buf()
	} else {
		workspace_root().join(path)
	};
	let mut lexical = PathBuf::new();
	for comp in abs.components() {
		match comp {
			Component::Prefix(p) => lexical.push(p.as_os_str()),
			Component::RootDir => lexical.push(comp.as_os_str()),
			Component::CurDir => {}
			Component::ParentDir => {
				let _ = lexical.pop();
			}
			Component::Normal(seg) => lexical.push(seg),
		}
	}

	let mut tail = Vec::new();
	let mut cursor = lexical.as_path();
	while !cursor.exists() {
		if let Some(name) = cursor.file_name() {
			tail.push(name.to_os_string());
		}
		match cursor.parent() {
			Some(parent) if !parent.as_os_str().is_empty() => cursor = parent,
			_ => break,
		}
	}

	let mut resolved = cursor
		.canonicalize_plain()
		.unwrap_or_else(|_| cursor.to_path_buf());
	for seg in tail.into_iter().rev() {
		resolved.push(seg);
	}
	resolved
}

fn cargo_config_target_dir(start_root: &Path) -> Option<PathBuf> {
	for ancestor in start_root.ancestors() {
		let dot_cargo = ancestor.join(".cargo");
		for candidate in [dot_cargo.join("config.toml"), dot_cargo.join("config")] {
			let Ok(raw) = fs::read_to_string(&candidate) else {
				continue;
			};
			let Ok(table) = toml::from_str::<toml::Table>(&raw) else {
				continue;
			};
			if let Some(target_dir) = table
				.get("build")
				.and_then(toml::Value::as_table)
				.and_then(|b| b.get("target-dir"))
				.and_then(toml::Value::as_str)
				.map(str::trim)
				.filter(|s| !s.is_empty())
			{
				let p = Path::new(target_dir);
				return Some(if p.is_absolute() {
					p.to_path_buf()
				} else {
					ancestor.join(p)
				});
			}
		}
	}
	None
}

fn default_workspace_target_dir(root: &Path) -> PathBuf {
	let mut workspace_manifest_dir = None;
	let mut cargo_lock_dir = None;
	for ancestor in root.ancestors() {
		if cargo_lock_dir.is_none() && ancestor.join("Cargo.lock").is_file() {
			cargo_lock_dir = Some(ancestor.to_path_buf());
		}
		let manifest = ancestor.join("Cargo.toml");
		if manifest.is_file()
			&& let Ok(raw) = fs::read_to_string(&manifest)
			&& let Ok(table) = toml::from_str::<toml::Table>(&raw)
			&& table.contains_key("workspace")
		{
			workspace_manifest_dir = Some(ancestor.to_path_buf());
		}
	}
	workspace_manifest_dir
		.or(cargo_lock_dir)
		.unwrap_or_else(|| root.to_path_buf())
		.join("target")
}

pub(crate) fn shared_host_target_dir_with_env(swarm_target_env: Option<&str>) -> PathBuf {
	if let Some(trimmed) = swarm_target_env.map(str::trim).filter(|s| !s.is_empty()) {
		let raw = Path::new(trimmed);
		let resolved = if raw.is_absolute() {
			raw.to_path_buf()
		} else {
			WORKSPACE_ROOT.join(raw)
		};
		return canonicalize_target_dir_key(&resolved);
	}
	canonicalize_target_dir_key(&default_workspace_target_dir(&WORKSPACE_ROOT))
}

pub(crate) fn shared_host_target_dir() -> PathBuf {
	let swarm_env = env::var("LOOP_SWARM_TARGET_DIR").ok();
	shared_host_target_dir_with_env(swarm_target_env_ref(&swarm_env))
}

#[inline]
fn swarm_target_env_ref(opt: &Option<String>) -> Option<&str> {
	opt.as_deref()
}

pub(crate) fn resolve_effective_cargo_target_dir_with_env(
	active_root: &Path,
	is_isolated: bool,
	cargo_target_env: Option<&str>,
	swarm_target_env: Option<&str>,
) -> PathBuf {
	if let Some(trimmed) = cargo_target_env.map(str::trim).filter(|s| !s.is_empty()) {
		let raw = Path::new(trimmed);
		let resolved = if raw.is_absolute() {
			raw.to_path_buf()
		} else {
			active_root.join(raw)
		};
		return canonicalize_target_dir_key(&resolved);
	}
	if is_isolated {
		return shared_host_target_dir_with_env(swarm_target_env);
	}
	if let Some(configured) = cargo_config_target_dir(active_root) {
		return canonicalize_target_dir_key(&configured);
	}
	canonicalize_target_dir_key(&default_workspace_target_dir(active_root))
}

/// Resolve the canonical effective Cargo target directory for the active task context.
pub(crate) fn effective_cargo_target_dir() -> PathBuf {
	let active_root = workspace_root();
	let is_isolated = is_isolated_worktree();
	let cargo_env = env::var("CARGO_TARGET_DIR").ok();
	let swarm_env = env::var("LOOP_SWARM_TARGET_DIR").ok();
	resolve_effective_cargo_target_dir_with_env(
		&active_root,
		is_isolated,
		cargo_env.as_deref(),
		swarm_env.as_deref(),
	)
}

/// Acquire the shared async Cargo lock handle for `target_dir`.
pub(crate) fn cargo_lock_for_target_dir(target_dir: &Path) -> Arc<tokio::sync::Mutex<()>> {
	let key = canonicalize_target_dir_key(target_dir);
	let mut guard = CARGO_TARGET_LOCKS.lock().unwrap_or_else(|e| e.into_inner());
	if let Some(existing) = guard.get(&key) {
		return Arc::clone(existing);
	}
	if guard.len() >= MAX_CACHED_TARGET_LOCKS {
		guard.retain(|_, lock| Arc::strong_count(lock) > 1);
	}
	let created = Arc::new(tokio::sync::Mutex::new(()));
	guard.insert(key, Arc::clone(&created));
	created
}

/// Acquire the async Cargo lock handle for the calling task's effective target directory.
pub(crate) fn active_cargo_lock() -> Arc<tokio::sync::Mutex<()>> {
	cargo_lock_for_target_dir(&effective_cargo_target_dir())
}

// ── Typed Verification State Machine ─────────────────────────────────────────

/// Path-free evidence captured from the task-local verification tracker.
#[derive(Clone, Debug, Default, serde::Deserialize, serde::Serialize, PartialEq, Eq)]
pub(crate) struct WorkerVerificationEvidence {
	pub mutations: bool,
	pub state: WorkerVerificationState,
	pub full_unfiltered: bool,
	pub source_revision: Option<String>,
}

#[derive(Clone, Debug, Default, serde::Deserialize, serde::Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum WorkerVerificationState {
	#[default]
	Missing,
	NotRequired,
	Passed,
	Failed,
	Stale,
	TargetedOnly,
}
#[derive(Debug, Default)]
struct VerifyInner {
	dirty_files: BTreeSet<String>,
	check_passed: bool,
	test_passed: bool,
	mutation_gen: u64,
	/// Source actually covered by the latest accepted FULL cargo_verify, if fingerprintable.
	verified_source_revision: Option<SourceRevision>,
	last_failed: bool,
	last_test_filtered: bool,
	stale_after_verify: bool,
	full_verify_recorded: bool,
}
/// Thread-safe tracker ensuring code mutations are validated with `cargo_check` and `cargo_test`.
#[derive(Debug, Default)]
pub(crate) struct VerificationTracker {
	inner: Mutex<VerifyInner>,
}

impl VerificationTracker {
	pub fn new() -> Self {
		Self::default()
	}

	/// Record a mutation to `rel_path`. If it affects Rust compilation/tests, marks the
	/// workspace unverified and returns a short reminder footer for tool output.
	pub fn record_mutation(&self, rel_path: &str) -> Option<String> {
		if !is_verifiable_build_file(rel_path) {
			return None;
		}
		let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
		guard.dirty_files.insert(rel_path.to_string());
		guard.stale_after_verify |= guard.verified_source_revision.is_some();
		guard.check_passed = false;
		guard.test_passed = false;
		guard.verified_source_revision = None;
		guard.last_failed = false;
		guard.last_test_filtered = false;
		guard.mutation_gen = guard.mutation_gen.wrapping_add(1);
		let count = guard.dirty_files.len();
		let noun = if count == 1 { "file" } else { "files" };
		Some(format!(
			"[verify: {count} build {noun} pending — run `cargo_verify`]"
		))
	}

	/// Current monotonic mutation generation counter.
	pub fn current_generation(&self) -> u64 {
		let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
		guard.mutation_gen
	}

	/// Record the outcome of `cargo_check` / `cargo clippy` gated against `start_gen`.
	/// If another worker mutated build files while `cargo check` was running, `dirty_files`
	/// remains unverified.
	pub fn record_check_for_gen(&self, ok: bool, start_gen: u64) {
		let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
		if !ok {
			guard.check_passed = false;
			guard.last_failed = true;
			return;
		}
		if guard.mutation_gen != start_gen {
			return;
		}
		guard.check_passed = true;
		if guard.test_passed {
			guard.dirty_files.clear();
		}
	}

	/// Record the outcome of `cargo_check` / `cargo clippy`.
	#[cfg(test)]
	pub fn record_check(&self, ok: bool) {
		let gen_now = self.current_generation();
		self.record_check_for_gen(ok, gen_now);
	}

	/// Record the outcome of `cargo_test` gated against `start_gen`.
	///
	/// Filtered test runs only validate a targeted subset and therefore never satisfy full
	/// verification or clear `dirty_files`.
	pub fn record_test_for_gen(&self, ok: bool, filtered: bool, start_gen: u64) {
		let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
		if !ok {
			guard.test_passed = false;
			guard.last_failed = true;
			guard.last_test_filtered = false;
			return;
		}
		if guard.mutation_gen != start_gen {
			return;
		}
		if filtered {
			guard.last_test_filtered = true;
			guard.last_failed = false;
			return;
		}
		guard.test_passed = true;
		guard.check_passed = true;
		guard.dirty_files.clear();
	}

	/// Atomically restore full check + test state and optionally stamp the exact source covered
	/// by a successful FULL cargo_verify. `None` means the source fingerprint was unavailable;
	/// it preserves legacy tracker behavior without acquiring a verified-current claim.
	/// Returns `false` if a concurrent tracked mutation advanced `mutation_gen`.
	pub fn record_full_verify_for_gen(
		&self,
		expected_gen: u64,
		source_revision: Option<SourceRevision>,
	) -> bool {
		let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
		if guard.mutation_gen != expected_gen {
			return false;
		}
		guard.check_passed = true;
		guard.test_passed = true;
		guard.dirty_files.clear();
		guard.verified_source_revision = source_revision;
		guard.full_verify_recorded = true;
		guard.stale_after_verify = false;
		guard.last_failed = false;
		guard.last_test_filtered = false;
		true
	}

	/// Restore legacy full check + test state without asserting source provenance.
	#[cfg(test)]
	pub fn restore_full_verify_for_gen(&self, expected_gen: u64) -> bool {
		self.record_full_verify_for_gen(expected_gen, None)
	}

	/// Exact source revision stamped by an accepted FULL cargo_verify, if any.
	pub fn verified_source_revision(&self) -> Option<SourceRevision> {
		let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
		guard.verified_source_revision.clone()
	}

	/// Record the outcome of `cargo_test`.
	#[cfg(test)]
	pub fn record_test(&self, ok: bool, filtered: bool) {
		let gen_now = self.current_generation();
		self.record_test_for_gen(ok, filtered, gen_now);
	}

	/// Reset dirty tracking when workspace state is reverted to a clean checkpoint.
	pub fn clear_after_restore(&self) {
		let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
		guard.dirty_files.clear();
		guard.check_passed = true;
		guard.test_passed = true;
		guard.verified_source_revision = None;
		guard.last_failed = false;
		guard.last_test_filtered = false;
		guard.stale_after_verify = false;
		guard.full_verify_recorded = false;
		guard.mutation_gen = guard.mutation_gen.wrapping_add(1);
	}

	pub fn needs_verification(&self) -> bool {
		let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
		!guard.dirty_files.is_empty()
	}

	/// Count of currently unverified build-relevant files.
	pub fn unverified_count(&self) -> usize {
		let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
		guard.dirty_files.len()
	}

	/// Capture only the evidence the worker lifecycle may use for a terminal decision.
	#[cfg(test)]
	pub fn worker_evidence(&self) -> WorkerVerificationEvidence {
		self.worker_evidence_at(&workspace_root())
	}

	pub fn worker_evidence_at(&self, root: &Path) -> WorkerVerificationEvidence {
		let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
		let mutations = guard.mutation_gen > 0;
		let revision = guard.verified_source_revision.clone();
		let current = source_revision_at(root);
		let revision_current = revision.is_some() && revision == current;
		let revision_stale = revision.is_some() && current.is_some() && revision != current;
		let full_unfiltered = guard.full_verify_recorded
			&& guard.check_passed
			&& guard.test_passed
			&& guard.dirty_files.is_empty()
			&& revision_current;
		let state = if !mutations {
			WorkerVerificationState::NotRequired
		} else if guard.last_failed {
			WorkerVerificationState::Failed
		} else if guard.stale_after_verify || revision_stale {
			WorkerVerificationState::Stale
		} else if full_unfiltered {
			WorkerVerificationState::Passed
		} else if guard.last_test_filtered || guard.check_passed || guard.test_passed {
			WorkerVerificationState::TargetedOnly
		} else {
			WorkerVerificationState::Missing
		};
		WorkerVerificationEvidence {
			mutations,
			state,
			full_unfiltered,
			source_revision: revision.map(|r| r.fingerprint),
		}
	}

	/// Snapshot of unverified build-relevant file paths and current check/test flags.
	pub fn pending_summary(&self) -> Option<(Vec<String>, bool, bool)> {
		let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
		if guard.dirty_files.is_empty() {
			None
		} else {
			Some((
				guard.dirty_files.iter().cloned().collect(),
				guard.check_passed,
				guard.test_passed,
			))
		}
	}
}

fn is_verifiable_build_file(rel_path: &str) -> bool {
	rel_path.ends_with(".rs")
		|| rel_path.ends_with("Cargo.toml")
		|| rel_path.ends_with("Cargo.lock")
		|| rel_path == "src/system.md"
		|| rel_path == "src/mayor_system.md"
}

// ── Path Sandboxing ──────────────────────────────────────────────────────────

fn normalize_lexical(path: &Path) -> Result<PathBuf, ToolExecutionError> {
	let mut out = PathBuf::new();
	for comp in path.components() {
		match comp {
			Component::Prefix(p) => out.push(p.as_os_str()),
			Component::RootDir => out.push(comp.as_os_str()),
			Component::CurDir => {}
			Component::ParentDir => {
				if !out.pop() {
					return Err(ToolExecutionError::permission_denied(
						"path escapes root directory",
					));
				}
			}
			Component::Normal(seg) => out.push(seg),
		}
	}
	Ok(out)
}

/// Resolve a user/model-supplied path safely inside [`WORKSPACE_ROOT`].
pub(crate) fn resolve_workspace_path(raw: &str) -> Result<PathBuf, ToolExecutionError> {
	let trimmed = raw.trim();
	if trimmed.is_empty() {
		return Err(ToolExecutionError::other("path cannot be empty"));
	}

	let active_root = workspace_root();
	let input = Path::new(trimmed);
	let joined = if input.is_absolute() {
		input.to_path_buf()
	} else {
		active_root.join(input)
	};

	let normalized = normalize_lexical(&joined)?;

	let mut ancestor = normalized.as_path();
	let mut tail_segments = Vec::new();
	while ancestor.symlink_metadata().is_err() {
		let Some(file_name) = ancestor.file_name() else {
			break;
		};
		tail_segments.push(file_name.to_os_string());
		let Some(parent) = ancestor.parent() else {
			break;
		};
		ancestor = parent;
	}

	let mut resolved = ancestor
		.canonicalize_plain()
		.map_err(|e| ToolExecutionError::other(format!("invalid path '{trimmed}': {e}")))?;

	for seg in tail_segments.into_iter().rev() {
		resolved.push(seg);
	}

	if !resolved.starts_with(&active_root) {
		return Err(ToolExecutionError::permission_denied(format!(
			"path '{trimmed}' resolves outside workspace '{}'",
			active_root.display()
		)));
	}

	// Block direct file access to workspace credential/secret files unless it's an existing directory.
	let is_existing_dir = resolved
		.symlink_metadata()
		.map(|m| m.is_dir())
		.unwrap_or(false);
	if !is_existing_dir && is_secret_path(&resolved) {
		return Err(ToolExecutionError::permission_denied(format!(
			"access to credential/secret file '{}' is blocked by workspace security policy",
			display_relative(&resolved)
		)));
	}

	ensure_workspace_read_allowed(&resolved)?;

	Ok(resolved)
}

fn canonical_rel_in_root(root: &Path, resolved: &Path) -> Result<String, ToolExecutionError> {
	match resolved.strip_prefix(root) {
		Ok(rel) if rel.as_os_str().is_empty() => Ok(".".to_string()),
		Ok(rel) => Ok(rel.to_string_lossy().replace('\\', "/")),
		Err(_) => Err(ToolExecutionError::permission_denied(format!(
			"path '{}' resolves outside workspace '{}'",
			resolved.display(),
			root.display()
		))),
	}
}

fn active_workspace_context() -> Option<SwarmTaskContext> {
	TASK_WORKSPACE_CTX
		.try_with(|ctx| ctx.clone())
		.ok()
		.or_else(current_session_workspace)
}

/// Enforce task-local read scope, including a stable interactive-session fallback.
pub(crate) fn ensure_workspace_read_allowed(
	resolved: &Path,
) -> Result<(), ToolExecutionError> {
	let Some(ctx) = active_workspace_context() else {
		return Ok(());
	};
	if ctx.scope.reads.is_empty() {
		return Ok(());
	}
	let rel = canonical_rel_in_root(&ctx.root, resolved)?;
	if ctx.scope.allows_read_rel(&rel) {
		Ok(())
	} else {
		Err(ToolExecutionError::permission_denied(format!(
			"read access to '{rel}' is denied by task scope (allowed reads: [{}])",
			ctx.scope.effective_reads().join(", ")
		)))
	}
}

/// Enforce task-local write scope, including a stable interactive-session fallback.
pub(crate) fn ensure_workspace_write_allowed(
	resolved: &Path,
) -> Result<(), ToolExecutionError> {
	let Some(ctx) = active_workspace_context() else {
		return Ok(());
	};
	let rel = canonical_rel_in_root(&ctx.root, resolved)?;
	if !ctx.scope.allows_read_rel(&rel) {
		return Err(ToolExecutionError::permission_denied(format!(
			"write access to '{rel}' is denied by task read scope (allowed reads: [{}])",
			ctx.scope.effective_reads().join(", ")
		)));
	}
	if ctx.scope.allows_write_rel(&rel) {
		Ok(())
	} else {
		Err(ToolExecutionError::permission_denied(format!(
			"write access to '{rel}' is denied by task owns scope (allowed owns: [{}])",
			ctx.scope.owns.join(", ")
		)))
	}
}

/// Resolve a user/model-supplied path safely inside [`workspace_root`] and enforce `owns` write scope.
pub(crate) fn resolve_workspace_write_path(raw: &str) -> Result<PathBuf, ToolExecutionError> {
	let resolved = resolve_workspace_path(raw)?;
	ensure_workspace_write_allowed(&resolved)?;
	Ok(resolved)
}

/// Returns `true` if `path` matches a sensitive credential, `.env`, or private key filename
/// that must never be ingested into LLM prompts or mutated by tools.
/// Safe committed templates (e.g. `.env.example`, `.env.sample`, `.env.template`) are allowed.
pub(crate) fn is_secret_path(path: &Path) -> bool {
	let Some(raw_name) = path.file_name().and_then(|n| n.to_str()) else {
		return false;
	};
	let lower = raw_name.to_ascii_lowercase();

	// Safe committed template suffixes are explicitly permitted.
	const SAFE_TEMPLATE_SUFFIXES: &[&str] = &[
		".example",
		".sample",
		".template",
		".dist",
		".schema",
		".md",
	];
	if SAFE_TEMPLATE_SUFFIXES.iter().any(|s| lower.ends_with(s)) {
		return false;
	}

	if lower == ".env"
		|| lower == ".env.toml"
		|| lower.starts_with(".env.")
		|| lower.ends_with(".env")
	{
		return true;
	}

	if matches!(
		lower.as_str(),
		".npmrc"
			| ".pypirc"
			| ".netrc"
			| "id_rsa"
			| "id_ed25519"
			| "id_ecdsa"
			| "id_dsa"
			| "credentials.json"
			| "service-account.json"
	) {
		return true;
	}

	matches!(
		Path::new(&lower).extension().and_then(|e| e.to_str()),
		Some("pem" | "key" | "p12" | "pfx" | "keystore")
	)
}

/// Read file bytes only if the file size does not exceed `max_bytes`, preventing OOM on huge files.
pub(crate) fn read_bounded_bytes(
	path: &Path,
	max_bytes: u64,
) -> Result<Vec<u8>, ToolExecutionError> {
	let meta = fs::metadata(path).map_err(|e| ToolExecutionError::other(e.to_string()))?;
	if meta.len() > max_bytes {
		return Err(ToolExecutionError::other(format!(
			"'{}' is {:.1} MiB, exceeding the {:.1} MiB tool safety limit",
			display_relative(path),
			meta.len() as f64 / (1024.0 * 1024.0),
			max_bytes as f64 / (1024.0 * 1024.0),
		)));
	}
	fs::read(path).map_err(|e| ToolExecutionError::other(e.to_string()))
}

/// Read UTF-8 text from `path` with a single file-descriptor open, 8 KiB stack binary prefix
/// sniff before full heap allocation, and `max_bytes` size enforcement.
pub(crate) fn read_bounded_utf8(
	path: &Path,
	max_bytes: u64,
) -> Result<String, ToolExecutionError> {
	let mut file =
		fs::File::open(path).map_err(|e| ToolExecutionError::other(e.to_string()))?;
	let meta = file
		.metadata()
		.map_err(|e| ToolExecutionError::other(e.to_string()))?;
	let len = meta.len();
	if len > max_bytes {
		return Err(ToolExecutionError::other(format!(
			"'{}' is {:.1} MiB, exceeding the {:.1} MiB tool safety limit",
			display_relative(path),
			len as f64 / (1024.0 * 1024.0),
			max_bytes as f64 / (1024.0 * 1024.0),
		)));
	}

	let mut prefix = [0u8; BINARY_SNIFF_BYTES];
	let mut sniffed = 0usize;
	while sniffed < BINARY_SNIFF_BYTES {
		let n = file
			.read(&mut prefix[sniffed..])
			.map_err(|e| ToolExecutionError::other(e.to_string()))?;
		if n == 0 {
			break;
		}
		sniffed += n;
	}
	if prefix[..sniffed].contains(&0) {
		return Err(ToolExecutionError::other(format!(
			"'{}' appears to be a binary file",
			display_relative(path)
		)));
	}

	let mut bytes = Vec::with_capacity((len as usize).max(sniffed));
	bytes.extend_from_slice(&prefix[..sniffed]);
	if sniffed == BINARY_SNIFF_BYTES {
		file.read_to_end(&mut bytes)
			.map_err(|e| ToolExecutionError::other(e.to_string()))?;
		if (bytes.len() as u64) > max_bytes {
			return Err(ToolExecutionError::other(format!(
				"'{}' is {:.1} MiB, exceeding the {:.1} MiB tool safety limit",
				display_relative(path),
				bytes.len() as f64 / (1024.0 * 1024.0),
				max_bytes as f64 / (1024.0 * 1024.0),
			)));
		}
	}

	String::from_utf8(bytes).map_err(|_| {
		ToolExecutionError::other(format!(
			"'{}' is not valid UTF-8 text",
			display_relative(path)
		))
	})
}

/// Atomically write `contents` to `path` via a sibling temporary file + `fs::rename`,
/// preventing half-truncated source files on crash, cancellation, or concurrent reads.
pub(crate) fn atomic_write_file(
	path: &Path,
	contents: &[u8],
) -> Result<(), ToolExecutionError> {
	ensure_workspace_write_allowed(path)?;
	let parent = path.parent().ok_or_else(|| {
		ToolExecutionError::other(format!(
			"cannot determine parent directory for '{}'",
			display_relative(path)
		))
	})?;
	if !parent.exists() {
		fs::create_dir_all(parent).map_err(|e| ToolExecutionError::other(e.to_string()))?;
	}

	let existing_perms = fs::metadata(path).ok().map(|m| m.permissions());
	let base_name = path.file_name().and_then(|n| n.to_str()).unwrap_or("file");
	let seq = ATOMIC_TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
	let tmp_path = parent.join(format!(
		".{base_name}.loop-tmp-{}-{seq}",
		std::process::id()
	));

	let write_res = (|| -> std::io::Result<()> {
		let mut file = fs::OpenOptions::new()
			.write(true)
			.create_new(true)
			.open(&tmp_path)?;
		file.write_all(contents)?;
		file.flush()?;
		if let Some(perms) = existing_perms {
			let _ = file.set_permissions(perms);
		}
		drop(file);
		fs::rename(&tmp_path, path)
	})();

	if let Err(err) = write_res {
		let _ = fs::remove_file(&tmp_path);
		return Err(ToolExecutionError::other(format!(
			"{}: {err}",
			display_relative(path)
		)));
	}

	Ok(())
}
/// Resolve a compiler/panic file path and return its relative path + `LINE#HASH|text`.
pub(crate) fn read_workspace_anchored_line(
	compiler_path: &str,
	line_no: usize,
) -> Option<(String, String)> {
	if line_no == 0 {
		return None;
	}
	let active_root = workspace_root();
	let raw_path = Path::new(compiler_path.trim());
	let candidates: [Option<PathBuf>; 3] = [
		Some(if raw_path.is_absolute() {
			raw_path.to_path_buf()
		} else {
			active_root.join(raw_path)
		}),
		active_root.parent().map(|p| p.join(raw_path)),
		active_root
			.file_name()
			.and_then(|crate_dir| raw_path.strip_prefix(crate_dir).ok())
			.map(|stripped| active_root.join(stripped)),
	];

	let canon = candidates
		.into_iter()
		.flatten()
		.find_map(|cand| cand.canonicalize_plain().ok())?;

	if !canon.starts_with(&active_root)
		|| !canon.is_file()
		|| is_secret_path(&canon)
		|| ensure_workspace_read_allowed(&canon).is_err()
	{
		return None;
	}

	let content = read_bounded_utf8(&canon, MAX_TOOL_FILE_BYTES).ok()?;
	let split = split_file_lines(&content);
	let line_text = *split.lines.get(line_no - 1)?;
	let rel = display_relative(&canon);
	let anchored = format!("{line_no}#{}|{line_text}", line_hash(line_text));
	Some((rel, anchored))
}

/// Reject destructive operations (`move_file`, `delete_file`) targeting `.` itself.
pub(crate) fn ensure_not_workspace_root(
	resolved: &Path,
	action: &str,
) -> Result<(), ToolExecutionError> {
	if resolved == workspace_root().as_path() {
		return Err(ToolExecutionError::permission_denied(format!(
			"refusing to {action} workspace root '.'"
		)));
	}
	Ok(())
}

/// Format `path` relative to [`workspace_root`] (returning `"."` for the root itself). Forward
/// slashes on every platform: these strings are read by the model, and an anchor written on one
/// machine has to mean the same on the next.
pub(crate) fn display_relative(path: &Path) -> String {
	let active_root = workspace_root();
	match path.strip_prefix(&active_root) {
		Ok(rel) if rel.as_os_str().is_empty() => ".".to_string(),
		#[cfg(not(windows))]
		Ok(rel) => rel.display().to_string(),
		#[cfg(windows)]
		Ok(rel) => rel.to_string_lossy().replace('\\', "/"),
		Err(_) => path.display().to_string(),
	}
}

/// Fast heuristic check for binary buffers by scanning up to the first 8 KiB for NUL bytes.
#[inline]
pub(crate) fn has_nul_byte(bytes: &[u8]) -> bool {
	let sample_len = bytes.len().min(BINARY_SNIFF_BYTES);
	bytes[..sample_len].contains(&0)
}

/// Compiled file glob filter supporting `*`, `**`, `?`, and `{a,b}` alternations.
pub(crate) struct GlobMatcher {
	regex: Regex,
	match_full_path: bool,
}

impl GlobMatcher {
	pub fn new(raw_glob: &str) -> Result<Self, ToolExecutionError> {
		let trimmed = raw_glob.trim();
		if trimmed.is_empty() {
			return Err(ToolExecutionError::other("`glob` pattern cannot be empty"));
		}

		let match_full_path = trimmed.contains('/');
		let mut pattern = String::from("^");
		let chars: Vec<char> = trimmed.chars().collect();
		let mut i = 0;
		let mut brace_depth = 0usize;

		while i < chars.len() {
			match chars[i] {
				'*' => {
					if i + 1 < chars.len() && chars[i + 1] == '*' {
						if i + 2 < chars.len() && chars[i + 2] == '/' {
							pattern.push_str("(?:.+/)?");
							i += 3;
						} else {
							pattern.push_str(".*");
							i += 2;
						}
					} else {
						pattern.push_str("[^/]*");
						i += 1;
					}
				}
				'?' => {
					pattern.push_str("[^/]");
					i += 1;
				}
				'{' => {
					brace_depth += 1;
					pattern.push_str("(?:");
					i += 1;
				}
				'}' if brace_depth > 0 => {
					brace_depth -= 1;
					pattern.push(')');
					i += 1;
				}
				',' if brace_depth > 0 => {
					pattern.push('|');
					i += 1;
				}
				'.' | '+' | '(' | ')' | '[' | ']' | '^' | '$' | '|' | '\\' => {
					pattern.push('\\');
					pattern.push(chars[i]);
					i += 1;
				}
				ch => {
					pattern.push(ch);
					i += 1;
				}
			}
		}

		if brace_depth > 0 {
			return Err(ToolExecutionError::other(format!(
				"unclosed '{{' in glob pattern '{trimmed}'"
			)));
		}

		pattern.push('$');
		let regex = RegexBuilder::new(&pattern).build().map_err(|e| {
			ToolExecutionError::other(format!("invalid glob '{trimmed}': {e}"))
		})?;

		Ok(Self {
			regex,
			match_full_path,
		})
	}

	pub fn is_match(&self, rel_path: &str, file_name: &str) -> bool {
		if self.match_full_path {
			self.regex.is_match(rel_path)
		} else {
			self.regex.is_match(file_name)
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[tokio::test]
	async fn interactive_session_scope_is_task_local_and_inherits_into_spawns() {
		assert_eq!(current_interactive_session(), None);

		with_interactive_session(71, async {
			assert_eq!(current_interactive_session(), Some(71));
			// Attribution is independent of the workspace sandbox task-local.
			assert!(current_task_context().is_none());

			let inherited =
				spawn_with_interactive_session(current_interactive_session(), async {
					current_interactive_session()
				})
				.await
				.expect("child task");
			assert_eq!(inherited, Some(71));

			// An explicit None must not pick up the parent's session by Tokio propagation.
			let unattributed =
				spawn_with_interactive_session(None, async { current_interactive_session() })
					.await
					.expect("unattributed child task");
			assert_eq!(unattributed, None);
		})
		.await;

		assert_eq!(current_interactive_session(), None);
	}

	#[test]
	fn verification_tracker_requires_both_check_and_test_before_clearing() {
		let tracker = VerificationTracker::new();
		assert!(!tracker.needs_verification());

		assert!(tracker.record_mutation("README.md").is_none());
		assert!(!tracker.needs_verification());

		assert!(tracker.record_mutation("src/lib.rs").is_some());
		assert!(tracker.needs_verification());
		assert_eq!(tracker.unverified_count(), 1);

		tracker.record_check(true);
		assert!(tracker.needs_verification());

		// Filtered/targeted test runs must never satisfy full verification or clear dirty state.
		tracker.record_test(true, true);
		assert!(tracker.needs_verification());
		assert_eq!(tracker.unverified_count(), 1);

		// Full (unfiltered) test pass satisfies check + test and clears dirty state.
		tracker.record_test(true, false);
		assert!(!tracker.needs_verification());

		tracker.record_mutation("src/main.rs");
		assert!(tracker.needs_verification());
		let g = tracker.current_generation();
		assert!(!tracker.restore_full_verify_for_gen(g.wrapping_add(1)));
		assert!(tracker.needs_verification());
		assert!(tracker.restore_full_verify_for_gen(g));
		assert!(!tracker.needs_verification());
	}

	#[test]
	fn per_target_cargo_lock_registry_shares_same_target_and_separates_distinct_targets() {
		let base = env::temp_dir().join(format!(
			"loop_cargo_lock_test_{}_{}",
			std::process::id(),
			ATOMIC_TMP_COUNTER.fetch_add(1, Ordering::Relaxed)
		));
		let ws_a = base.join("ws_a");
		let ws_b = base.join("ws_b");
		fs::create_dir_all(&ws_a).unwrap();
		fs::create_dir_all(&ws_b).unwrap();

		let target_a_pre = ws_a.join("target");
		let lock_a1 = cargo_lock_for_target_dir(&target_a_pre);
		let lock_a2 = cargo_lock_for_target_dir(&ws_a.join("./sub/../target"));
		assert!(
			Arc::ptr_eq(&lock_a1, &lock_a2),
			"lexically equivalent target paths must share the same Mutex"
		);

		// Creating the target directory afterwards must still map to the exact same key.
		fs::create_dir_all(&target_a_pre).unwrap();
		let lock_a3 = cargo_lock_for_target_dir(&target_a_pre);
		assert!(
			Arc::ptr_eq(&lock_a1, &lock_a3),
			"pre-creation and post-creation target dir must return identical Mutex"
		);

		let lock_b = cargo_lock_for_target_dir(&ws_b.join("target"));
		assert!(
			!Arc::ptr_eq(&lock_a1, &lock_b),
			"distinct target directories must get independent Mutex instances"
		);

		// Effective target dir honors shared swarm target dir across isolated worktrees.
		let shared = base.join("shared-target");
		let shared_str = shared.to_str().unwrap();
		let eff_iso_a =
			resolve_effective_cargo_target_dir_with_env(&ws_a, true, None, Some(shared_str));
		let eff_iso_b =
			resolve_effective_cargo_target_dir_with_env(&ws_b, true, None, Some(shared_str));
		assert_eq!(eff_iso_a, eff_iso_b);
		assert!(Arc::ptr_eq(
			&cargo_lock_for_target_dir(&eff_iso_a),
			&cargo_lock_for_target_dir(&eff_iso_b)
		));

		let _ = fs::remove_dir_all(&base);
	}

	#[test]
	fn workspace_sandbox_rejects_parent_escape_and_allows_nested_targets() {
		assert!(resolve_workspace_path("../../../../etc/passwd").is_err());
		let inside = resolve_workspace_path("src/nonexistent_dir/new_file.rs").unwrap();
		assert!(inside.starts_with(&*WORKSPACE_ROOT));
	}

	#[test]
	fn content_revision_is_fixed_width_stable_and_content_sensitive() {
		assert_eq!(fnv1a64(b""), 0xcbf2_9ce4_8422_2325);
		let a = content_revision("hello\nworld\n");
		assert_eq!(a.len(), 16);
		assert!(
			a.bytes()
				.all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
		);
		assert_eq!(a, content_revision("hello\nworld\n"));
		assert_ne!(a, content_revision("hello\nworld!"));
		assert_ne!(a, content_revision(""));
	}

	#[test]
	fn glob_matcher_handles_extensions_and_recursive_paths() {
		let ext = GlobMatcher::new("*.{rs,toml}").unwrap();
		assert!(ext.is_match("src/main.rs", "main.rs"));
		assert!(ext.is_match("Cargo.toml", "Cargo.toml"));
		assert!(!ext.is_match("README.md", "README.md"));

		let tree = GlobMatcher::new("src/**/*.rs").unwrap();
		assert!(tree.is_match("src/main.rs", "main.rs"));
		assert!(tree.is_match("src/loop_v1/tui/render.rs", "render.rs"));
		assert!(!tree.is_match("tests/foo.rs", "foo.rs"));

		assert!(GlobMatcher::new("*.{rs,toml").is_err());
	}

	#[test]
	fn secret_guard_blocks_credentials_and_allows_templates() {
		assert!(is_secret_path(Path::new(".env")));
		assert!(is_secret_path(Path::new(".env.toml")));
		assert!(is_secret_path(Path::new(".env.production")));
		assert!(is_secret_path(Path::new("keys/server.pem")));
		assert!(is_secret_path(Path::new("id_ed25519")));
		assert!(is_secret_path(Path::new(".npmrc")));

		assert!(!is_secret_path(Path::new(".env.example")));
		assert!(!is_secret_path(Path::new(".env.toml.example")));
		assert!(!is_secret_path(Path::new(".env.sample")));
		assert!(!is_secret_path(Path::new("src/loop_v1/dotenv.rs")));

		assert!(resolve_workspace_path(".env.toml").is_err());
		assert!(resolve_workspace_path(".env").is_err());
	}

	#[test]
	fn verification_tracker_rejects_stale_generation_clear() {
		let tracker = VerificationTracker::new();
		tracker.record_mutation("src/a.rs");
		let gen_before = tracker.current_generation();

		// Simulate a concurrent worker mutating `src/b.rs` while check/test were in flight.
		tracker.record_mutation("src/b.rs");
		tracker.record_check_for_gen(true, gen_before);
		tracker.record_test_for_gen(true, false, gen_before);
		assert!(
			tracker.needs_verification(),
			"stale generation check/test must not clear concurrent mutations"
		);

		let gen_latest = tracker.current_generation();
		tracker.record_test_for_gen(true, false, gen_latest);
		assert!(!tracker.needs_verification());
	}
	#[test]
	fn read_bounded_utf8_sniffs_binary_prefix_and_reads_large_utf8() {
		let tmp = env::temp_dir().join(format!(
			"loop_read_bounded_test_{}_{}",
			std::process::id(),
			ATOMIC_TMP_COUNTER.fetch_add(1, Ordering::Relaxed)
		));
		fs::create_dir_all(&tmp).unwrap();

		// 1. Multi-chunk UTF-8 text (> BINARY_SNIFF_BYTES) with multi-byte char straddling 8192 boundary
		let text_path = tmp.join("large_utf8.txt");
		let mut expected = "a".repeat(BINARY_SNIFF_BYTES - 1);
		expected.push('🦀'); // 4-byte UTF-8 sequence crossing byte 8191..8195
		expected.push_str(&"line\n".repeat(1000));
		fs::write(&text_path, expected.as_bytes()).unwrap();
		let got = read_bounded_utf8(&text_path, 1024 * 1024).unwrap();
		assert_eq!(got, expected);

		// 2. Binary file > BINARY_SNIFF_BYTES with NUL in first 8 KiB rejected immediately
		let bin_path = tmp.join("asset.bin");
		let mut bin_data = vec![b'x'; BINARY_SNIFF_BYTES * 4];
		bin_data[128] = 0;
		fs::write(&bin_path, &bin_data).unwrap();
		let err = read_bounded_utf8(&bin_path, 1024 * 1024).unwrap_err();
		assert!(err.to_string().contains("binary file"));

		// 3. Size cap enforced
		let cap_err = read_bounded_utf8(&text_path, 1024).unwrap_err();
		assert!(cap_err.to_string().contains("safety limit"));

		let _ = fs::remove_dir_all(&tmp);
	}
	#[tokio::test]
	async fn task_local_workspace_isolates_root_and_verification_state() {
		let tmp = env::temp_dir().join(format!(
			"loop_task_local_ws_{}_{}",
			std::process::id(),
			ATOMIC_TMP_COUNTER.fetch_add(1, Ordering::Relaxed)
		));
		fs::create_dir_all(tmp.join("src")).unwrap();
		fs::write(tmp.join("src/lib.rs"), "pub fn isolated() {}\n").unwrap();

		let ctx = SwarmTaskContext::new_root(1, 4).with_worktree(tmp.clone());
		with_task_workspace(ctx, async {
			assert!(is_isolated_worktree());
			let resolved = resolve_workspace_path("src/lib.rs").unwrap();
			assert!(resolved.starts_with(tmp.canonicalize_plain().unwrap()));
			// Escaping back to the host workspace root from an isolated worktree is denied!
			let host_file = WORKSPACE_ROOT.join("Cargo.toml");
			assert!(resolve_workspace_path(host_file.to_str().unwrap()).is_err());

			active_verify_tracker().record_mutation("src/lib.rs");
			assert_eq!(active_verify_tracker().unverified_count(), 1);
		})
		.await;

		assert!(!is_isolated_worktree());
		let _ = fs::remove_dir_all(&tmp);
	}

	#[tokio::test]
	async fn task_scope_enforces_read_and_write_denial_across_workspace_tools() {
		use super::super::checkpoint::CheckpointWorkspace;
		use super::super::fs_read::ReadFile;
		use super::super::fs_write::{
			PatchLines, append_file, create_directory, delete_file, move_file, write_file,
		};
		use super::super::refactor::RefactorRename;
		use rig::tool::Tool;
		use serde_json::json;
		use std::time::{SystemTime, UNIX_EPOCH};

		async fn call_tool<T: Tool>(
			tool: T,
			args: serde_json::Value,
		) -> Result<T::Output, T::Error>
		where
			T::Args: serde::de::DeserializeOwned,
		{
			let parsed: T::Args = serde_json::from_value(args).expect("valid tool args");
			let mut tool_ctx = rig::tool::ToolContext::new();
			tool.call(&mut tool_ctx, parsed).await
		}
		let nanos = SystemTime::now()
			.duration_since(UNIX_EPOCH)
			.expect("clock")
			.as_nanos();
		let temp_root = std::env::temp_dir()
			.join(format!("loop-scope-tools-{}-{nanos}", std::process::id()));
		fs::create_dir_all(temp_root.join("owned")).expect("create owned");
		fs::create_dir_all(temp_root.join("readonly")).expect("create readonly");
		fs::create_dir_all(temp_root.join("forbidden")).expect("create forbidden");

		fs::write(
			temp_root.join("owned/lib.rs"),
			"pub fn alpha_val() -> i32 {\n\t1\n}\n",
		)
		.expect("seed owned");
		fs::write(
			temp_root.join("readonly/util.rs"),
			"pub fn alpha_val() -> i32 {\n\t2\n}\n",
		)
		.expect("seed readonly");
		fs::write(
			temp_root.join("forbidden/secret_mod.rs"),
			"pub fn hidden() {}\n",
		)
		.expect("seed forbidden");

		let canonical_root = temp_root.canonicalize_plain().expect("canonical temp root");
		let scope = TaskScope::try_for_workspace(
			&canonical_root,
			["owned/**"],
			["owned", "readonly/util.rs"],
		)
		.expect("valid scope");

		let mut ctx = SwarmTaskContext::new_root(1, 4).with_scope(scope);
		ctx.root = canonical_root.clone();

		with_task_workspace(ctx, async {
			// Read boundary: owned and explicit reads allowed; forbidden & workspace root denied.
			assert!(resolve_workspace_path("owned/lib.rs").is_ok());
			assert!(resolve_workspace_path("readonly/util.rs").is_ok());
			assert!(resolve_workspace_path("forbidden/secret_mod.rs").is_err());
			assert!(resolve_workspace_path(".").is_err());

			assert!(
				call_tool(ReadFile, json!({ "file": "readonly/util.rs" }))
					.await
					.is_ok()
			);
			assert!(
				call_tool(ReadFile, json!({ "file": "forbidden/secret_mod.rs" }))
					.await
					.is_err()
			);

			// Write boundary: fs_write primitives allow `owned` and deny `readonly` + `forbidden`.
			assert!(write_file("owned/extra.txt".into(), "hello\n".into()).is_ok());
			assert!(
				append_file(
					"owned/extra.txt".into(),
					"world\n".into(),
					Some(true),
					Some(true)
				)
				.is_ok()
			);
			assert!(create_directory("owned/subdir".into()).is_ok());
			assert!(
				move_file(
					"owned/extra.txt".into(),
					"owned/subdir/moved.txt".into(),
					Some(false)
				)
				.is_ok()
			);
			assert!(delete_file("owned/subdir/moved.txt".into(), Some(false)).is_ok());

			assert!(write_file("readonly/util.rs".into(), "// nope\n".into()).is_err());
			assert!(
				append_file(
					"readonly/util.rs".into(),
					"// nope\n".into(),
					Some(true),
					Some(true)
				)
				.is_err()
			);
			assert!(create_directory("readonly/sub".into()).is_err());
			assert!(delete_file("readonly/util.rs".into(), Some(false)).is_err());
			assert!(
				move_file(
					"owned/lib.rs".into(),
					"readonly/moved.rs".into(),
					Some(true)
				)
				.is_err()
			);
			assert!(
				move_file(
					"readonly/util.rs".into(),
					"owned/stolen.rs".into(),
					Some(true)
				)
				.is_err()
			);

			// patch_lines denies readonly, allows owned.
			assert!(
				call_tool(
					PatchLines,
					json!({
						"file": "readonly/util.rs",
						"edits": [{ "op": "append", "replacement": "// nope" }]
					}),
				)
				.await
				.is_err()
			);
			assert!(
				call_tool(
					PatchLines,
					json!({
						"file": "owned/lib.rs",
						"edits": [{ "op": "append", "replacement": "pub fn extra_fn() -> i32 { 3 }" }]
					}),
				)
				.await
				.is_ok()
			);

			// refactor_rename denies readonly target and succeeds inside owned.
			assert!(
				call_tool(
					RefactorRename,
					json!({ "find": "util_val", "replace": "hacked", "path": "readonly/util.rs" }),
				)
				.await
				.is_err()
			);
			assert!(
				call_tool(
					RefactorRename,
					json!({ "find": "extra_fn", "replace": "owned_renamed", "path": "owned" }),
				)
				.await
				.is_ok()
			);

			// checkpoint_workspace scopes full save/restore to owned without touching readonly/forbidden.
			assert!(
				call_tool(
					CheckpointWorkspace,
					json!({ "action": "save", "name": "ro", "files": ["readonly/util.rs"] }),
				)
				.await
				.is_err()
			);
			call_tool(
				CheckpointWorkspace,
				json!({ "action": "save", "name": "scoped" }),
			)
			.await
			.expect("scoped save");
			write_file("owned/lib.rs".into(), "corrupted\n".into()).unwrap();
			write_file("owned/extra.txt".into(), "temp\n".into()).unwrap();
			call_tool(
				CheckpointWorkspace,
				json!({ "action": "restore", "name": "scoped" }),
			)
			.await
			.expect("scoped restore");
			assert!(
				fs::read_to_string(canonical_root.join("owned/lib.rs"))
					.unwrap()
					.contains("owned_renamed")
			);
			assert!(!canonical_root.join("owned/extra.txt").exists());
			assert!(canonical_root.join("readonly/util.rs").exists());
			assert!(canonical_root.join("forbidden/secret_mod.rs").exists());
		})
		.await;

		let _ = fs::remove_dir_all(&canonical_root);
	}
}

#[cfg(test)]
mod worker_evidence_tests {
	use super::*;

	#[test]
	fn worker_evidence_separates_missing_filtered_failed_and_unmutated() {
		let tracker = VerificationTracker::new();
		assert_eq!(
			tracker.worker_evidence().state,
			WorkerVerificationState::NotRequired
		);

		tracker.record_mutation("src/lib.rs");
		assert_eq!(
			tracker.worker_evidence().state,
			WorkerVerificationState::Missing
		);
		tracker.record_check_for_gen(true, 1);
		tracker.record_test_for_gen(true, true, 1);
		assert_eq!(
			tracker.worker_evidence().state,
			WorkerVerificationState::TargetedOnly
		);
		tracker.record_test_for_gen(false, false, 1);
		assert_eq!(
			tracker.worker_evidence().state,
			WorkerVerificationState::Failed
		);
	}

	#[test]
	fn worker_evidence_requires_current_full_revision_and_detects_staleness() {
		let Some(revision) = source_revision_at(&workspace_root()) else {
			return;
		};
		let tracker = VerificationTracker::new();
		tracker.record_mutation("src/lib.rs");
		tracker.record_check_for_gen(true, 1);
		tracker.record_test_for_gen(true, false, 1);
		assert!(tracker.record_full_verify_for_gen(1, Some(revision)));
		let passed = tracker.worker_evidence();
		assert_eq!(passed.state, WorkerVerificationState::Passed);
		assert!(passed.full_unfiltered);
		assert!(passed.source_revision.is_some());

		tracker.record_mutation("src/lib.rs");
		assert_eq!(
			tracker.worker_evidence().state,
			WorkerVerificationState::Stale
		);
	}
}
