use std::sync::Arc;

use super::{BudgetEnforcementHook, SharedBudget};
use refinery_tools::session::{SessionScope, with_session_scope};

#[tokio::test]
async fn active_orchestrator_binding_uses_current_session_budget() {
	let hook = BudgetEnforcementHook::orchestrator_active_session();
	for id in [81, 82] {
		let budget = Arc::new(SharedBudget::default());
		let expected = Arc::clone(&budget);
		let scope = SessionScope::interactive(id, budget);
		let selected = with_session_scope(scope, async { hook.shared() }).await;
		assert!(Arc::ptr_eq(&selected, &expected));
	}
}
