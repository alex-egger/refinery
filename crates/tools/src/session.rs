//! Unified interactive-session context propagated across asynchronous boundaries.
//!
//! A session scope is deliberately separate from TASK_WORKSPACE_CTX: interactive tabs own
//! stable host-root state, while delegated workers temporarily install their own worktree and
//! lineage context inside the originating session.

use std::future::Future;
use std::sync::Arc;

use refinery_base::config::{
	SharedBudget, active_budget, with_session_budget, with_session_budget_sync,
};

use crate::workspace::{
	SwarmTaskContext, TaskScope, current_interactive_session, current_task_context,
	with_optional_interactive_session, with_optional_interactive_session_sync,
};

/// Cloneable, `Send + 'static` state owned by one interactive session.
#[derive(Debug, Clone)]
pub struct SessionScope {
	pub interactive_id: Option<u64>,
	pub workspace: Option<SwarmTaskContext>,
	pub budget: Arc<SharedBudget>,
}

tokio::task_local! {
	/// Stable interactive state. Unlike `TASK_WORKSPACE_CTX`, this is never replaced by a worker
	/// worktree, so background work always retains its originating tab's tracker and budget.
	static SESSION_SCOPE: SessionScope;
}

impl SessionScope {
	/// Construct an explicit host-root scope with independent verification and normal host access.
	///
	/// `interactive_id` is optional so callers can explicitly suppress origin inheritance. The
	/// workspace remains present even for an unattributed scope; absence of attribution does not
	/// imply absence of session-local accounting or verification.
	pub fn new(interactive_id: Option<u64>, budget: Arc<SharedBudget>) -> Self {
		let workspace = SwarmTaskContext::new_root(0, 0)
			.with_fresh_verification()
			.with_scope(TaskScope::default());
		Self {
			interactive_id,
			workspace: Some(workspace),
			budget,
		}
	}

	/// Construct an attributed interactive host-tab scope.
	pub fn interactive(interactive_id: u64, budget: Arc<SharedBudget>) -> Self {
		Self::new(Some(interactive_id), budget)
	}

	/// Capture the complete interactive scope without adopting a delegated worker's workspace.
	///
	/// Stable session state is preferred. Legacy worker tasks without a session retain their
	/// explicit task workspace; installing this scope never widens an existing session.
	pub fn capture() -> Self {
		current_session_scope().unwrap_or_else(|| Self {
			interactive_id: current_interactive_session(),
			workspace: current_session_workspace().or_else(current_task_context),
			budget: active_budget(),
		})
	}
}

/// Snapshot the current unified interactive scope, if one is installed.
pub fn current_session_scope() -> Option<SessionScope> {
	SESSION_SCOPE.try_with(|scope| scope.clone()).ok()
}

/// Snapshot only the stable interactive workspace, excluding delegated worker contexts.
pub fn current_session_workspace() -> Option<SwarmTaskContext> {
	SESSION_SCOPE
		.try_with(|scope| scope.workspace.clone())
		.ok()
		.flatten()
}

/// Run `future` with unified session, optional interactive-origin, and budget task locals.
///
/// This function never installs `TASK_WORKSPACE_CTX`; delegated-worker detection therefore stays
/// strict and root orchestration gates retain their legacy behavior.
pub async fn with_session_scope<F, T>(scope: SessionScope, future: F) -> T
where
	F: Future<Output = T>,
{
	let interactive_id = scope.interactive_id;
	let budget = Arc::clone(&scope.budget);
	SESSION_SCOPE
		.scope(scope, async move {
			with_optional_interactive_session(interactive_id, async move {
				with_session_budget(budget, future).await
			})
			.await
		})
		.await
}

/// Synchronous counterpart to [`with_session_scope`] for non-async orchestration paths.
pub fn with_session_scope_sync<F, R>(scope: SessionScope, f: F) -> R
where
	F: FnOnce() -> R,
{
	let interactive_id = scope.interactive_id;
	let budget = Arc::clone(&scope.budget);
	SESSION_SCOPE.sync_scope(scope, || {
		with_optional_interactive_session_sync(interactive_id, || {
			with_session_budget_sync(budget, f)
		})
	})
}

/// Spawn `future` with every component of `scope` explicitly propagated into the Tokio task.
pub fn spawn_with_session_scope<F>(
	scope: SessionScope,
	future: F,
) -> tokio::task::JoinHandle<F::Output>
where
	F: Future + Send + 'static,
	F::Output: Send + 'static,
{
	tokio::spawn(with_session_scope(scope, future))
}

#[cfg(test)]
mod tests;
