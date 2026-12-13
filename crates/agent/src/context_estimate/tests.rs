use super::*;
use rig::message::{Message, ToolResult, ToolResultContent, UserContent};

#[test]
fn context_accounting_totals_and_contributors() {
	let messages = vec![
		Message::user("Please analyze this codebase and explain the context architecture."),
		Message::assistant("Here is the plan:\n[code block folded (50 lines)]\nDone."),
		Message::User {
			content: vec![UserContent::ToolResult(ToolResult {
				call: rig::message::ProviderCallId::new("c1").unwrap().into(),
				name: rig::message::ToolName::new("read_file").unwrap(),
				content: vec![ToolResultContent::text(
					"[Output of 'read_file' error for 'foo.rs' (20L, 500 chars) pruned from history — error resolved by subsequent successful edit]",
				)],
				is_error: false,
			})],
		},
	];

	let active_tools = vec!["read_file".to_string(), "grep".to_string()];
	let estimate =
		estimate_context_accounting(&messages, Some(&active_tools), &ModelSpec::Kimi);

	assert_eq!(estimate.tools.total_active_count, 2);
	assert!(estimate.tools.total_schema_bytes > 0);
	assert!(estimate.tools.total_schema_tokens > 0);

	assert_eq!(estimate.tombstoned_count, 1);
	assert_eq!(estimate.folded_count, 1);
	assert_eq!(estimate.largest_contributors.len(), 3);

	// Assert largest contributor is ordered
	assert!(
		estimate.largest_contributors[0].tokens >= estimate.largest_contributors[1].tokens
	);

	// Grand totals check
	assert_eq!(
		estimate.total_estimated_tokens,
		estimate.system_prompt.tokens
			+ estimate.tools.total_schema_tokens
			+ estimate.history.total_tokens
	);
	assert_eq!(
		estimate.total_estimated_chars,
		estimate.system_prompt.chars
			+ estimate.tools.total_schema_bytes
			+ estimate.history.total_chars
	);
}

#[test]
fn effective_active_tools_captured_from_budget() {
	let budget = active_budget();
	budget.set_effective_active_tools(vec!["read_file".into()]);

	let estimate = estimate_context_accounting(&[], None, &ModelSpec::Kimi);
	assert_eq!(estimate.tools.total_active_count, 1);
	assert_eq!(estimate.tools.native_active_count, 1);

	// Soft landing simulation (empty active tools)
	budget.set_effective_active_tools(vec![]);
	let estimate_soft = estimate_context_accounting(&[], None, &ModelSpec::Kimi);
	assert_eq!(estimate_soft.tools.total_active_count, 0);
	assert_eq!(estimate_soft.tools.total_schema_bytes, 0);
	assert_eq!(estimate_soft.tools.total_schema_tokens, 0);
}
