//! Task-local `SwarmTaskContext` sandbox, swarm scope helpers, and interactive session attribution.

use std::{path::PathBuf, sync::Arc};

use crate::loop_v1::paths::CanonicalizeExt;
use crate::loop_v1::session::current_session_workspace;
use crate::loop_v1::swarm::contract::AutonomyEnvelope;
use crate::loop_v1::swarm::worktree::TaskScope;

use super::verify::VerificationTracker;
use super::{WORKSPACE_ROOT, WORKSPACE_VERIFY};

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
}
