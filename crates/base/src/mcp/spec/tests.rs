use super::*;

#[test]
fn browser_command_exposes_full_cdp_tool_catalog() {
	let command = &DEFAULT_MCP_SERVERS
		.iter()
		.find(|spec| spec.name == "cdp")
		.expect("built-in CDP MCP server")
		.command;
	assert!(!command.contains("--slim"));
	assert!(command.contains("--no-usage-statistics"));
}
