use super::*;
use crate::workspace::{
	active_task_scope, active_verify_tracker, current_task_context, with_task_workspace,
	workspace_root,
};
use refinery_base::config::BudgetConfig;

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
	let scope =
		SessionScope::interactive(42, Arc::new(SharedBudget::new(BudgetConfig::default())));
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
	let budget_a = Arc::new(SharedBudget::new(BudgetConfig {
		max_session_cost_usd: Some(5.0),
		..Default::default()
	}));
	let budget_b = Arc::new(SharedBudget::new(BudgetConfig {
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
