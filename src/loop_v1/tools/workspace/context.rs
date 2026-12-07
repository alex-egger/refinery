//! Task-local `SwarmTaskContext` sandbox, swarm scope helpers, and interactive session attribution.

use std::{path::PathBuf, sync::Arc};

use super::TaskScope;
use crate::loop_v1::paths::CanonicalizeExt;
use crate::loop_v1::tools::session::current_session_workspace;
use refinery_base::AutonomyEnvelope;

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
	pub tool_policy: Option<super::policy::TaskToolPolicy>,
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

#[cfg(test)]
pub(crate) use refinery_base::session::with_interactive_session;
/// The tag of the interactive session a task came from is the base's: the ledger records it.
pub(crate) use refinery_base::session::{
	current_interactive_session, with_optional_interactive_session,
	with_optional_interactive_session_sync,
};

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn current_task_context_is_none_outside_a_workspace_scope() {
		// Attribution is independent of the workspace sandbox task-local.
		assert!(current_task_context().is_none());
	}
}
