use super::*;

#[test]
fn ignores_short_tool_outputs() {
	let mut msgs = vec![
		Message::user("do something"),
		make_tool_msg("create_directory", "created directory: src/test"),
		Message::user("next"),
		make_tool_msg("cargo_fmt", "cargo fmt: passed"),
	];

	let stats = prune_messages_in_place(&mut msgs, 0);
	assert_eq!(stats.tool_results_pruned, 0);
	assert_eq!(stats.chars_saved, 0);
}

#[test]
fn prunes_superseded_file_reads() {
	let large_output = "line 1\nline 2\n".to_string() + &"y".repeat(400);
	let mut msgs = vec![
		Message::user("read it"),
		make_tool_msg("read_file", &format!("file: src/sample.rs\n{large_output}")),
		Message::user("read it again"),
		make_tool_msg("read_file", &format!("file: src/sample.rs\n{large_output}")),
	];

	let stats = prune_messages_in_place(&mut msgs, 1);
	assert_eq!(stats.tool_results_pruned, 1);

	if let Message::User { content } = &msgs[1]
		&& let UserContent::ToolResult(tr) = &content[0]
		&& let ToolResultContent::Text(t) = &tr.content[0]
	{
		assert!(
			t.text
				.contains("superseded by subsequent read of the same file")
		);
	}
}

#[test]
fn prunes_resolved_failed_patches() {
	let failed_output = format!(
		"patch failed: src/sample.rs anchor mismatch line 42\nerror[E0308]: mismatched types\n{}",
		"trace ".repeat(40)
	);
	let mut msgs = vec![
		Message::user("apply patch"),
		make_tool_msg("patch_lines", &failed_output),
		Message::user("fix patch"),
		make_tool_msg("patch_lines", "patched: src/sample.rs (1 edit)"),
	];

	let stats = prune_messages_in_place(&mut msgs, 1);
	assert_eq!(stats.tool_results_pruned, 1);

	if let Message::User { content } = &msgs[1]
		&& let UserContent::ToolResult(tr) = &content[0]
		&& let ToolResultContent::Text(t) = &tr.content[0]
	{
		assert!(
			t.text
				.contains("error resolved by subsequent successful edit")
		);
	}
}

#[test]
fn prunes_stale_grep_results() {
	let grep_output =
		"grep: 35 matches across 5 files\n".to_string() + &"src/foo.rs:1#a|match\n".repeat(20);
	let mut msgs = vec![
		Message::user("find matches"),
		make_tool_msg("grep", &grep_output),
		Message::user("next action"),
		make_tool_msg("patch_lines", "patched: src/foo.rs (1 edit)"),
	];

	let stats = prune_messages_in_place(&mut msgs, 1);
	assert_eq!(stats.tool_results_pruned, 1);

	if let Message::User { content } = &msgs[1]
		&& let UserContent::ToolResult(tr) = &content[0]
		&& let ToolResultContent::Text(t) = &tr.content[0]
	{
		assert!(t.text.starts_with("grep: 35 matches across 5 files"));
		assert!(
			t.text
				.contains("pruned from context history to conserve tokens")
		);
	}
}

#[test]
fn prunes_bloated_assistant_tool_call_arguments_in_older_turns() {
	use rig::message::{AssistantContent, AssistantMessage, ToolCall, ToolFunction, ToolName};

	let big_file_content = "a".repeat(500);
	let tc = ToolCall::from_wire(
		"call_1",
		ToolFunction::new(
			ToolName::new("write_file").unwrap(),
			serde_json::json!({
				"file": "src/big.rs",
				"content": big_file_content
			}),
		),
	);

	let mut msgs = vec![
		Message::user("write big file"),
		Message::Assistant(AssistantMessage::new(vec![AssistantContent::ToolCall(tc)])),
		make_tool_msg("write_file", "write_file: wrote 500 chars to src/big.rs"),
		Message::user("next action"),
		make_tool_msg("cargo_check", "cargo check: ok"),
	];

	let stats = prune_messages_in_place(&mut msgs, 1);
	assert!(stats.tool_calls_pruned >= 1);
	assert!(stats.chars_saved > 200);

	if let Message::Assistant(asst) = &msgs[1]
		&& let AssistantContent::ToolCall(tc) = &asst.content[0]
	{
		let content_str = tc.function.arguments["content"].as_str().unwrap();
		assert!(content_str.contains("<file content omitted:"));
		assert!(content_str.contains("src/big.rs"));
	}
}

#[test]
fn patch_failure_detection_remains_case_insensitive() {
	assert!(is_patch_failure_text("ERROR: mismatched types"));
	assert!(is_patch_failure_text("PRE-FLIGHT CHECK FAILED on src/x.rs"));
	assert!(is_patch_failure_text("tool Failed to write"));
	assert!(!is_patch_failure_text("cargo check: ok"));
}
