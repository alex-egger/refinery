use super::*;

#[test]
fn aggressive_and_ultra_save_more_tokens_than_balanced() {
	let history = realistic_multi_turn_history();
	let before = estimate_messages_tokens(&history);

	let (balanced, _) = prune_messages_with_options(
		&history,
		&PruneOptions::for_mode(CompactionMode::Balanced),
	);
	let (aggressive, _) = prune_messages_with_options(
		&history,
		&PruneOptions::for_mode(CompactionMode::Aggressive),
	);
	let (ultra, _) =
		prune_messages_with_options(&history, &PruneOptions::for_mode(CompactionMode::Ultra));

	let balanced_saved = before - estimate_messages_tokens(&balanced);
	let aggressive_saved = before - estimate_messages_tokens(&aggressive);
	let ultra_saved = before - estimate_messages_tokens(&ultra);
	assert!(
		aggressive_saved > balanced_saved,
		"aggressive={aggressive_saved}, balanced={balanced_saved}"
	);
	assert!(
		ultra_saved > aggressive_saved,
		"ultra={ultra_saved}, aggressive={aggressive_saved}"
	);

	let savings =
		estimate_prune_savings(&history, &PruneOptions::for_mode(CompactionMode::Ultra));
	assert_eq!(savings.assistant_msgs_compressed, 5);
	assert!(savings.chars_saved > 0);
}

#[test]
fn compact_and_minimal_tombstones_are_single_line_and_dense() {
	let output = format!("file: src/foo.rs (50L)\n{}", "q".repeat(600));

	let mut compact = vec![
		make_tool_msg("read_file", &output),
		make_tool_msg("read_file", &output),
	];
	let stats = prune_messages_in_place_with_options(
		&mut compact,
		&PruneOptions::for_mode(CompactionMode::Aggressive),
	);
	assert_eq!(stats.tool_results_pruned, 1);
	let compact_text = tool_output_text(&compact[0]);
	assert!(!compact_text.contains('\n'));
	assert!(compact_text.contains("pruned"));
	assert!(compact_text.len() < output.len() / 4);

	let mut minimal = vec![
		make_tool_msg("read_file", &output),
		make_tool_msg("read_file", &output),
	];
	let stats = prune_messages_in_place_with_options(
		&mut minimal,
		&PruneOptions::for_mode(CompactionMode::Ultra),
	);
	assert_eq!(stats.tool_results_pruned, 2);
	let minimal_text = tool_output_text(&minimal[0]);
	assert!(!minimal_text.contains('\n'));
	assert!(minimal_text.contains("pruned"));
	assert!(minimal_text.len() < output.len() / 6);
}

#[test]
fn extra_tool_call_arguments_are_compressed() {
	let mut opts = PruneOptions::for_mode(CompactionMode::Ultra);
	opts.char_threshold = 20;

	let long_task = "日本語で計画を立てる ".repeat(30);
	let long_prompt = "another very long prompt ".repeat(30);
	let long_thought = "reasoning ".repeat(40);
	let long_code = "fn step() {}\n".repeat(40);
	let long_find = "needle ".repeat(30);
	let long_replacement = "fn replacement() {}\n".repeat(40);
	let long_script = "let x = 1;\n".repeat(40);

	let mut messages = vec![
		Message::user("do work"),
		make_tool_call_msg(
			"delegate_task",
			serde_json::json!({
				"task": long_task,
				"tasks": [{"prompt": long_prompt}],
			}),
		),
		make_tool_call_msg(
			"sequentialthinking",
			serde_json::json!({ "thought": long_thought }),
		),
		make_tool_call_msg(
			"ast_query",
			serde_json::json!({ "file": "src/x.rs", "code": long_code }),
		),
		make_tool_call_msg(
			"patch_lines",
			serde_json::json!({
				"file": "src/x.rs",
				"edits": [{
					"find": long_find,
					"replacement": long_replacement,
					"replace": long_replacement,
				}],
			}),
		),
		make_tool_call_msg("evaluate", serde_json::json!({ "script": long_script })),
		make_tool_msg("delegate_task", "ok"),
		make_tool_msg("cargo_check", "ok"),
	];

	let pristine = messages.clone();

	let stats = prune_messages_in_place_with_options(&mut messages, &opts);
	assert!(stats.tool_calls_pruned >= 8, "{:?}", stats);

	let delegate = assistant_tool_args(&messages[1]);
	let task = delegate["task"].as_str().unwrap();
	assert!(task.contains("<prompt omitted:"));
	assert!(task.chars().take(60).count() <= 60);
	assert!(
		delegate["tasks"][0]["prompt"]
			.as_str()
			.unwrap()
			.contains("<prompt omitted:")
	);

	let thought = assistant_tool_args(&messages[2])["thought"]
		.as_str()
		.unwrap();
	assert_eq!(
		thought,
		format!("<thought omitted: {} chars>", long_thought.len())
	);
	assert!(
		assistant_tool_args(&messages[3])["code"]
			.as_str()
			.unwrap()
			.starts_with("<code omitted:")
	);

	let edit = &assistant_tool_args(&messages[4])["edits"][0];
	assert!(
		edit["find"]
			.as_str()
			.unwrap()
			.starts_with("<snippet omitted:")
	);
	assert!(
		edit["replace"]
			.as_str()
			.unwrap()
			.starts_with("<snippet omitted:")
	);
	assert!(
		edit["replacement"]
			.as_str()
			.unwrap()
			.starts_with("<replacement omitted:")
	);
	assert!(
		assistant_tool_args(&messages[5])["script"]
			.as_str()
			.unwrap()
			.starts_with("<script omitted:")
	);

	let savings = estimate_prune_savings(&pristine, &opts);
	assert_eq!(savings.chars_saved, stats.chars_saved);
}

#[test]
fn older_assistant_prose_and_fenced_blocks_compress_safely() {
	let long = format!(
		"```rust\nfn one() {{}}\nfn two() {{}}\nfn three() {{}}\n```\n{}\n{}",
		"日本語 café 😀 purpose ".repeat(30),
		"tail 末尾 ".repeat(30)
	);
	let recent = format!("recent {}", "keep me ".repeat(100));
	let recent_original = recent.clone();

	let mut opts = PruneOptions::standard(0);
	opts.compress_assistant_prose = true;
	opts.assistant_prose_threshold = 200;
	opts.tombstone_style = TombstoneStyle::Compact;
	opts.keep_recent_assistant_turns = 1;

	let mut messages = vec![
		Message::assistant(long.clone()),
		Message::assistant("short"),
		Message::assistant(recent),
	];
	let stats = prune_messages_in_place_with_options(&mut messages, &opts);
	assert_eq!(stats.assistant_msgs_compressed, 1);
	assert_eq!(assistant_text(&messages[1]), "short");
	assert_eq!(assistant_text(&messages[2]), recent_original);

	let compressed = assistant_text(&messages[0]);
	assert!(compressed.len() < long.len());
	assert!(compressed.contains("[code block omitted: 5 lines]"));
	assert!(compressed.contains("chars compressed"));
	assert!(!compressed.contains("fn one"));

	assert_eq!(truncate_chars("日本語😀abc", 4), "日本語😀");
	assert_eq!(tail_chars("日本語😀abc", 3), "abc");

	opts.tombstone_style = TombstoneStyle::Minimal;
	opts.keep_recent_assistant_turns = 0;
	let mut minimal_messages = vec![Message::assistant(long.clone())];
	let stats = prune_messages_in_place_with_options(&mut minimal_messages, &opts);
	assert_eq!(stats.assistant_msgs_compressed, 1);
	let compressed_minimal = assistant_text(&minimal_messages[0]);
	assert!(compressed_minimal.len() * 2 < long.len());
	assert!(compressed_minimal.contains("[+"));
	assert!(!compressed_minimal.contains("chars compressed"));
}
