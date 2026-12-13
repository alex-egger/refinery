use std::sync::Arc;

use super::{ScopedTurn, remove_turn_with_own_scope};
use refinery_budget::{BudgetConfig, SharedBudget};
use refinery_tools::session::{SessionScope, current_session_scope, with_session_scope_sync};
use refinery_tui::SessionId;

fn scope_for(id: SessionId) -> SessionScope {
	SessionScope::interactive(id, Arc::new(SharedBudget::new(BudgetConfig::default())))
}

fn inert_turn(id: SessionId, scope: SessionScope) -> ScopedTurn<&'static str> {
	ScopedTurn {
		session_id: id,
		scope,
		turn: "inert",
	}
}

#[test]
fn cancelling_the_only_turn_uses_its_own_scope_and_leaves_no_turns() {
	let mut turns = vec![inert_turn(7, scope_for(7))];

	let (removed, scope) = remove_turn_with_own_scope(&mut turns, 7).expect("only turn");

	assert_eq!(removed.session_id, 7);
	assert_eq!(scope.interactive_id, Some(7));
	assert!(turns.is_empty(), "the sole running turn must be gone");
	let observed = with_session_scope_sync(scope, || {
		current_session_scope()
			.expect("cancellation scope installed")
			.interactive_id
	});
	assert_eq!(observed, Some(7));
}

#[test]
fn cancelling_the_last_turn_never_indexes_the_successor() {
	let mut turns = vec![
		inert_turn(3, scope_for(3)),
		inert_turn(5, scope_for(5)),
		inert_turn(9, scope_for(9)),
	];

	let (removed, scope) = remove_turn_with_own_scope(&mut turns, 9).expect("last turn");

	assert_eq!(removed.session_id, 9);
	assert_eq!(scope.interactive_id, Some(9));
	assert_eq!(
		turns
			.iter()
			.map(|entry| entry.session_id)
			.collect::<Vec<_>>(),
		vec![3, 5],
		"earlier tabs keep their own running turns"
	);
}

#[test]
fn cancelling_a_middle_turn_does_not_adopt_the_successors_scope() {
	let mut turns = vec![
		inert_turn(3, scope_for(3)),
		inert_turn(5, scope_for(5)),
		inert_turn(9, scope_for(9)),
	];

	let (removed, scope) = remove_turn_with_own_scope(&mut turns, 5).expect("middle turn");

	assert_eq!(removed.session_id, 5);
	assert_eq!(
		scope.interactive_id,
		Some(5),
		"cancelling tab #5 must not inherit successor tab #9's scope"
	);
	let observed = with_session_scope_sync(scope, || {
		current_session_scope()
			.expect("cancellation scope installed")
			.interactive_id
	});
	assert_eq!(observed, Some(5));
	assert_eq!(
		turns
			.iter()
			.map(|entry| entry.session_id)
			.collect::<Vec<_>>(),
		vec![3, 9],
		"surviving turns keep their order"
	);
	assert_eq!(turns[0].scope.interactive_id, Some(3));
	assert_eq!(turns[1].scope.interactive_id, Some(9));
}

#[test]
fn cancelling_an_unknown_turn_leaves_all_tabs_untouched() {
	let mut turns = vec![inert_turn(3, scope_for(3)), inert_turn(9, scope_for(9))];

	assert!(remove_turn_with_own_scope(&mut turns, 42).is_none());
	assert_eq!(
		turns
			.iter()
			.map(|entry| entry.session_id)
			.collect::<Vec<_>>(),
		vec![3, 9]
	);
}
