//! Tests for the session accounting and the wording that goes with a dollar total.

use super::*;

#[test]
fn the_wording_names_the_calls_with_no_price_only_when_there_are_any() {
	assert_eq!(unpriced_note(0), "");
	assert_eq!(unpriced_note(1), ", and 1 call with no price");
	assert_eq!(unpriced_note(12), ", and 12 calls with no price");
	assert_eq!(unpriced_tag(0), "");
	assert_eq!(unpriced_tag(12), " +12");
}

#[test]
fn a_turn_is_unpriced_when_it_names_no_price_and_priced_when_it_names_zero() {
	let reported_free = TurnUsageSummary {
		turn_cost: Some(0.0),
		..TurnUsageSummary::default()
	};
	assert!(!unpriced(&reported_free), "a reported zero is a price");
	assert!(unpriced(&TurnUsageSummary::default()));
}

#[test]
fn unpriced_requests_are_counted_and_the_notice_is_said_once() {
	let budget = SharedBudget::default();
	assert_eq!(budget.session_unpriced_requests(), 0);
	budget.record_unpriced_request();
	budget.record_unpriced_request();
	assert_eq!(budget.session_unpriced_requests(), 2);

	assert!(budget.take_unpriced_notice().is_none());
	budget.set_unpriced_notice("first said once".to_string());
	assert_eq!(
		budget.take_unpriced_notice().as_deref(),
		Some("first said once")
	);
	assert!(budget.take_unpriced_notice().is_none(), "taken once");
}
