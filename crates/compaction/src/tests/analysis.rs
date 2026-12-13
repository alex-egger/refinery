use super::*;

#[test]
fn analyze_context_tokens_counts_serialized_tool_call_arguments() {
	use rig::message::{AssistantContent, AssistantMessage, ToolCall, ToolFunction};

	let arguments = serde_json::json!({
		"file": "src/big.rs",
		"content": "café 😀\n".repeat(100),
	});
	let tc = ToolCall::from_wire(
		"call_1",
		ToolFunction::new(ToolName::new("write_file").unwrap(), arguments.clone()),
	);
	let messages = vec![
		Message::user("hello world"),
		Message::assistant("thinking"),
		Message::Assistant(AssistantMessage::new(vec![AssistantContent::ToolCall(tc)])),
	];

	let breakdown = analyze_context_tokens(&messages);
	let expected_user_chars = "hello world".len();
	let expected_asst_chars = "thinking".len();
	let expected_tool_chars = "write_file".len() + json_serialized_len(&arguments);
	assert_eq!(breakdown.message_count, messages.len());
	assert_eq!(breakdown.user_tokens, expected_user_chars / 4);
	assert_eq!(breakdown.assistant_tokens, expected_asst_chars / 4);
	assert_eq!(breakdown.tool_tokens, expected_tool_chars / 4);
	assert_eq!(
		breakdown.total_chars,
		expected_user_chars + expected_asst_chars + expected_tool_chars
	);
	assert_eq!(breakdown.total_tokens, breakdown.total_chars / 4);
}

#[test]
fn prune_stats_summary_keeps_legacy_format() {
	let legacy = PruneStats {
		tool_results_pruned: 1,
		chars_saved: 10,
		estimated_tokens_saved: 2,
		..PruneStats::default()
	};
	assert_eq!(
		legacy.summary(),
		"pruned 1 tool result(s) (saved 10 chars, ~2 tokens)"
	);

	let prose_only = PruneStats {
		assistant_msgs_compressed: 2,
		chars_saved: 100,
		estimated_tokens_saved: 25,
		..PruneStats::default()
	};
	assert!(!prose_only.is_empty());
	assert_eq!(
		prose_only.summary(),
		"pruned 2 assistant turn(s) (saved 100 chars, ~25 tokens)"
	);
}
