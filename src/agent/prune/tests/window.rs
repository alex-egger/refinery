use super::*;

#[test]
fn prune_messages_preserves_input_and_untouched_messages() {
	let large_output = format!("file: src/sample.rs\n{}", "q".repeat(600));
	let messages = vec![
		Message::user("prompt"),
		make_tool_msg("read_file", &large_output),
		make_tool_msg("read_file", &large_output),
		Message::user("final prompt"),
	];

	let (pruned, stats) = prune_messages(&messages, 1);
	assert_eq!(pruned.len(), messages.len());
	assert_eq!(stats.tool_results_inspected, 1);
	assert_eq!(stats.tool_results_pruned, 1);
	assert_eq!(
		stats.chars_saved,
		large_output.len() - tool_output_text(&pruned[1]).len()
	);
	assert_eq!(stats.estimated_tokens_saved, stats.chars_saved / 4);

	// The caller's slice must not be modified by the copying variant.
	assert_eq!(tool_output_text(&messages[1]), large_output);
	assert_eq!(tool_output_text(&messages[2]), large_output);

	// User prompts and the recent tool turn remain byte-for-byte unchanged.
	for (msg, expected) in [(&pruned[0], "prompt"), (&pruned[3], "final prompt")] {
		let Message::User { content } = msg else {
			panic!("expected a user message");
		};
		assert!(matches!(&content[0], UserContent::Text(t) if t.text == expected));
	}
	assert_eq!(tool_output_text(&pruned[2]), large_output);
	assert!(
		tool_output_text(&pruned[1])
			.contains("superseded by subsequent read of the same file")
	);
}

#[test]
fn keeps_all_turns_when_recent_window_covers_history() {
	let output = format!("file: src/keep.rs\n{}", "z".repeat(400));
	let mut messages = vec![
		make_tool_msg("read_file", &output),
		make_tool_msg("read_file", &output),
	];

	let stats = prune_messages_in_place(&mut messages, DEFAULT_KEEP_TOOL_TURNS);
	assert!(stats.is_empty());
	assert_eq!(stats.chars_saved, 0);
	assert_eq!(tool_output_text(&messages[0]), output);
	assert_eq!(tool_output_text(&messages[1]), output);
}

#[test]
fn preserves_recent_turns_and_prunes_older_large_tool_outputs() {
	let large_output = "line 1\nline 2\n".to_string() + &"x".repeat(500);

	let mut msgs = vec![
		Message::user("prompt 1"),
		Message::assistant("running read_file"),
		make_tool_msg(
			"read_file",
			&format!("file: src/sample.rs (50L)\n{large_output}"),
		),
		Message::assistant("running patch"),
		make_tool_msg("patch_lines", "patched: src/sample.rs (1 edit)"),
		Message::user("prompt 2"),
		Message::assistant("checking code"),
		make_tool_msg("cargo_check", &format!("cargo check: ok\n{large_output}")),
		Message::user("prompt 3"),
		Message::assistant("recent step"),
		make_tool_msg("read_file", &format!("file: src/other.rs\n{large_output}")),
	];

	// With `keep_recent_tool_turns = 1`, the last tool msg ("src/other.rs") must be untouched!
	let stats = prune_messages_in_place(&mut msgs, 1);
	assert!(stats.tool_results_pruned >= 1);
	assert!(stats.chars_saved > 400);

	// First read_file was for src/sample.rs, which was patched in a later turn!
	if let Message::User { content } = &msgs[2]
		&& let UserContent::ToolResult(tr) = &content[0]
		&& let ToolResultContent::Text(t) = &tr.content[0]
	{
		assert!(t.text.contains("pruned from history"));
		assert!(t.text.contains("modified in subsequent turn"));
	}

	// Most recent tool result (turn 3) must be 100% untouched!
	if let Message::User { content } = &msgs[10]
		&& let UserContent::ToolResult(tr) = &content[0]
		&& let ToolResultContent::Text(t) = &tr.content[0]
	{
		assert!(t.text.contains(&"x".repeat(500)));
	}
}
