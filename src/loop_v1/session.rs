//! Unified interactive-session context propagated across asynchronous boundaries.
//!
//! A session scope is deliberately separate from [`TASK_WORKSPACE_CTX`]: interactive tabs own
//! stable host-root state, while delegated workers temporarily install their own worktree and
//! lineage context inside the originating session.

use std::future::Future;
use std::sync::Arc;

use crate::loop_v1::{
	budget::{SharedBudget, active_budget, with_session_budget, with_session_budget_sync},
	tools::workspace::{
		SwarmTaskContext, TaskScope, current_interactive_session, current_task_context,
		with_optional_interactive_session, with_optional_interactive_session_sync,
	},
};

/// Cloneable, `Send + 'static` state owned by one interactive session.
#[derive(Debug, Clone)]
pub(crate) struct SessionScope {
	pub(crate) interactive_id: Option<u64>,
	pub(crate) workspace: Option<SwarmTaskContext>,
	pub(crate) budget: Arc<SharedBudget>,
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
	pub(crate) fn new(interactive_id: Option<u64>, budget: Arc<SharedBudget>) -> Self {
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
	pub(crate) fn interactive(interactive_id: u64, budget: Arc<SharedBudget>) -> Self {
		Self::new(Some(interactive_id), budget)
	}

	/// Capture the complete interactive scope without adopting a delegated worker's workspace.
	///
	/// Stable session state is preferred. Legacy worker tasks without a session retain their
	/// explicit task workspace; installing this scope never widens an existing session.
	pub(crate) fn capture() -> Self {
		current_session_scope().unwrap_or_else(|| Self {
			interactive_id: current_interactive_session(),
			workspace: current_session_workspace().or_else(current_task_context),
			budget: active_budget(),
		})
	}
}

/// Snapshot the current unified interactive scope, if one is installed.
pub(crate) fn current_session_scope() -> Option<SessionScope> {
	SESSION_SCOPE.try_with(|scope| scope.clone()).ok()
}

/// Snapshot only the stable interactive workspace, excluding delegated worker contexts.
pub(crate) fn current_session_workspace() -> Option<SwarmTaskContext> {
	SESSION_SCOPE
		.try_with(|scope| scope.workspace.clone())
		.ok()
		.flatten()
}

/// Run `future` with unified session, optional interactive-origin, and budget task locals.
///
/// This function never installs `TASK_WORKSPACE_CTX`; delegated-worker detection therefore stays
/// strict and root orchestration gates retain their legacy behavior.
pub(crate) async fn with_session_scope<F, T>(scope: SessionScope, future: F) -> T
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
pub(crate) fn with_session_scope_sync<F, R>(scope: SessionScope, f: F) -> R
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
pub(crate) fn spawn_with_session_scope<F>(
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
mod tests {
	use super::*;
	use crate::loop_v1::{
		budget::BudgetConfig,
		tools::workspace::{
			active_task_scope, active_verify_tracker, current_task_context,
			with_task_workspace, workspace_root,
		},
	};

	#[tokio::test]
	async fn spawned_scope_inherits_origin_budget_and_stable_workspace() {
		let budget = Arc::new(SharedBudget::new(BudgetConfig::default()));
		let mut scope = SessionScope::interactive(41, Arc::clone(&budget));
		scope.workspace.as_mut().unwrap().scope = TaskScope::read_only();
		let session_verify = scope.workspace.as_ref().unwrap().verify.clone();
		let session_root = scope.workspace.as_ref().unwrap().root.clone();

		let child_budget = Arc::clone(&budget);
		let child_verify = Arc::clone(&session_verify);
		with_session_scope(scope, async move {
			let child_scope = SessionScope::capture();
			let inherited = spawn_with_session_scope(child_scope, async move {
				(
					current_interactive_session(),
					Arc::ptr_eq(&active_budget(), &child_budget),
					workspace_root(),
					Arc::ptr_eq(&active_verify_tracker(), &child_verify),
					current_task_context(),
					active_task_scope(),
				)
			})
			.await
			.expect("scoped child");

			assert_eq!(inherited.0, Some(41));
			assert!(inherited.1, "child retained the local budget");
			assert_eq!(inherited.2, session_root);
			assert!(inherited.3, "child retained the session tracker");
			assert!(inherited.4.is_none(), "a session is not a worker");
			let child_task_scope = inherited.5.expect("session scope fallback");
			assert!(child_task_scope.read_only);
			assert!(child_task_scope.allows_read_rel("src/lib.rs"));
			assert!(!child_task_scope.allows_write_rel("src/lib.rs"));

			let unattributed = SessionScope {
				interactive_id: None,
				..SessionScope::capture()
			};
			let child_budget = Arc::clone(&budget);
			let origin = spawn_with_session_scope(unattributed, async move {
				(
					current_interactive_session(),
					Arc::ptr_eq(&active_budget(), &child_budget),
				)
			})
			.await
			.expect("explicitly unattributed child");
			assert_eq!(origin, (None, true));
		})
		.await;
	}

	#[tokio::test]
	async fn capture_does_not_adopt_a_delegated_worktree_as_session_workspace() {
		let scope = SessionScope::interactive(
			42,
			Arc::new(SharedBudget::new(BudgetConfig::default())),
		);
		let host_root = scope.workspace.as_ref().unwrap().root.clone();
		let worker = SwarmTaskContext::new_root(1, 4)
			.with_worktree(std::env::temp_dir().join("session-scope-worker-probe"));

		with_session_scope(scope, async {
			with_task_workspace(worker, async {
				assert!(current_task_context().is_some());
				assert_ne!(workspace_root(), host_root);
				let captured = SessionScope::capture();
				assert_eq!(captured.workspace.unwrap().root, host_root);
			})
			.await;
		})
		.await;
	}

	#[test]
	fn synchronous_scope_preserves_worker_detection_and_session_fallbacks() {
		let mut scope =
			SessionScope::new(None, Arc::new(SharedBudget::new(BudgetConfig::default())));
		scope.workspace.as_mut().unwrap().scope = TaskScope::read_only();
		let expected_root = scope.workspace.as_ref().unwrap().root.clone();
		with_session_scope_sync(scope, || {
			assert!(current_task_context().is_none());
			assert_eq!(workspace_root(), expected_root);
			assert_eq!(current_interactive_session(), None);
			assert!(active_task_scope().is_some_and(|scope| scope.read_only));
		});
	}

	#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
	async fn overlapping_tabs_keep_independent_budgets_and_verification_trackers() {
		let barrier = Arc::new(tokio::sync::Barrier::new(2));
		let budget_a = Arc::new(SharedBudget::new(crate::loop_v1::budget::BudgetConfig {
			max_session_cost_usd: Some(5.0),
			..Default::default()
		}));
		let budget_b = Arc::new(SharedBudget::new(crate::loop_v1::budget::BudgetConfig {
			max_session_cost_usd: Some(9.0),
			..Default::default()
		}));
		let scope_a = SessionScope::interactive(71, Arc::clone(&budget_a));
		let scope_b = SessionScope::interactive(72, Arc::clone(&budget_b));
		let barrier_a = Arc::clone(&barrier);
		let task_a = spawn_with_session_scope(scope_a, async move {
			barrier_a.wait().await;
			tokio::task::yield_now().await;
			active_budget().record_spend(1.25, 11);
			assert_eq!(current_interactive_session(), Some(71));
			assert!(current_task_context().is_none());
			(
				current_interactive_session(),
				active_budget(),
				active_verify_tracker(),
			)
		});
		let barrier_b = Arc::clone(&barrier);
		let task_b = spawn_with_session_scope(scope_b, async move {
			barrier_b.wait().await;
			tokio::task::yield_now().await;
			active_budget().record_spend(2.5, 22);
			assert_eq!(current_interactive_session(), Some(72));
			assert!(current_task_context().is_none());
			(
				current_interactive_session(),
				active_budget(),
				active_verify_tracker(),
			)
		});
		let (id_a, active_a, verify_a) = task_a.await.expect("tab A task");
		let (id_b, active_b, verify_b) = task_b.await.expect("tab B task");
		assert_eq!((id_a, id_b), (Some(71), Some(72)));
		assert!(Arc::ptr_eq(&active_a, &budget_a));
		assert!(Arc::ptr_eq(&active_b, &budget_b));
		assert!(!Arc::ptr_eq(&active_a, &active_b));
		assert!(!Arc::ptr_eq(&verify_a, &verify_b));
		assert_eq!(budget_a.session_cost_usd(), 1.25);
		assert_eq!(budget_a.session_tokens(), 11);
		assert_eq!(budget_b.session_cost_usd(), 2.5);
		assert_eq!(budget_b.session_tokens(), 22);
	}
}
