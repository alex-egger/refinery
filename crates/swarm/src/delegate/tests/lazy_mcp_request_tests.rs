use super::*;

#[test]
fn undiscovered_requested_mcp_fails_closed_with_discovery_hint() {
	let spec = SubagentSpec {
		prompt: "Use the requested MCP tool".to_string(),
		tool_policy: Some(TaskToolPolicy {
			mcp_tools: Some(vec!["ddgs/search_text".to_string()]),
			..TaskToolPolicy::default()
		}),
		..SubagentSpec::default()
	};
	let Err(error) = prepare_subagent_launch(spec, false) else {
		panic!("undiscovered MCP request unexpectedly prepared a child");
	};
	assert!(error.to_string().contains("/mcp discover"));
}
