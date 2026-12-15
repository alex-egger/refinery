//! Tests for the published tool cost.

use super::*;

#[test]
fn a_published_cost_round_trips_through_the_context() {
	let mut ctx = rig::tool::ToolContext::new();
	assert!(ctx.result::<ToolCostUsd>().unwrap().is_none());
	ctx.insert_result(ToolCostUsd(0.010)).unwrap();
	assert_eq!(
		ctx.result::<ToolCostUsd>().unwrap(),
		Some(ToolCostUsd(0.010))
	);
}

#[test]
fn a_cost_survives_being_carried_as_the_result_context() {
	let mut ctx = rig::tool::ToolContext::new();
	ctx.insert_result(ToolCostUsd(1.0 / 3.0)).unwrap();
	let carried = ctx.result_context();
	assert_eq!(
		carried.get::<ToolCostUsd>().unwrap(),
		Some(ToolCostUsd(1.0 / 3.0)),
		"the value a hook reads is the one the tool published"
	);
}
