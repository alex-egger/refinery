use super::*;

/// The schemas of the offered tools are in the fixed cost, and they are counted for every
/// tool a Standard root session is offered on the default model.
#[test]
fn the_fixed_cost_counts_the_schemas_of_the_offered_tools() {
	let cost = fixed_cost();
	assert!(cost.prompt_tokens > 0, "{cost:?}");
	assert!(cost.schema_tokens > 0, "{cost:?}");
	let offered = root_tools(
		OrchestratorMode::Standard,
		&SwarmConfig::default(),
		&[],
		&ModelSpec::Kimi,
		true,
		true,
	);
	assert_eq!(cost.tool_count, offered.len());
}
