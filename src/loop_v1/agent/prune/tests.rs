//! Unit tests covering configuration, token analysis, protection, and pruning execution.

use super::analysis::{analyze_context_tokens, estimate_messages_tokens, json_serialized_len};
use super::config::{
	CompactionConfig, CompactionMode, CompactionRuntime, DEFAULT_KEEP_TOOL_TURNS,
	PruneOptions, TombstoneStyle,
};
use super::engine::{
	estimate_prune_savings, prune_messages, prune_messages_in_place,
	prune_messages_in_place_with_options, prune_messages_with_options,
};
use super::protect::is_patch_failure_text;
use super::render::{tail_chars, truncate_chars};
use super::stats::PruneStats;
use rig::message::{
	Message, ProviderCallId, ToolName, ToolResult, ToolResultContent, UserContent,
};
use std::sync::RwLock;

fn make_tool_msg(name: &str, output: &str) -> Message {
	Message::User {
		content: vec![UserContent::ToolResult(ToolResult {
			call: ProviderCallId::new("call_1").unwrap().into(),
			name: ToolName::new(name).unwrap(),
			content: vec![ToolResultContent::text(output)],
			is_error: false,
		})],
	}
}

fn tool_output_text(msg: &Message) -> &str {
	let Message::User { content } = msg else {
		panic!("expected a user message");
	};
	let UserContent::ToolResult(tr) = &content[0] else {
		panic!("expected a tool result");
	};
	let ToolResultContent::Text(t) = &tr.content[0] else {
		panic!("expected text tool output");
	};
	&t.text
}

#[test]
fn json_serialized_len_matches_to_string_byte_for_byte() {
	let cases: &[(&str, serde_json::Value)] = &[
		(
			"nested objects",
			serde_json::json!({"outer": {"inner": {"flag": true}}, "empty": {}, "none": null}),
		),
		(
			"nested arrays",
			serde_json::json!([1, [2, [3, 4]], {"items": [false, true, null]}]),
		),
		(
			"escaped UTF-8 string",
			serde_json::json!("quote: \" backslash: \\ newline: \n tab: \t café 日本語 😀"),
		),
		(
			"numbers",
			serde_json::json!([0, -42, 123.4567, 1e30, 1e-7, -0.0, u64::MAX, i64::MIN]),
		),
		(
			"booleans and null",
			serde_json::json!({"t": true, "f": false, "n": null}),
		),
		("bare scalars", serde_json::Value::Bool(true)),
		("bare null", serde_json::Value::Null),
	];

	for (label, value) in cases {
		let serialized = serde_json::to_string(value).unwrap();
		assert_eq!(
			json_serialized_len(value),
			serialized.len(),
			"length mismatch for {label}: {serialized}"
		);
	}

	// A large nested value forces many small writes through the counting sink.
	let big = serde_json::Value::Array(
		(0..512)
			.map(|i| {
				serde_json::json!({
					"i": i,
					"text": "café 😀\n\"",
					"ok": true,
					"nothing": null
				})
			})
			.collect(),
	);
	assert_eq!(
		json_serialized_len(&big),
		serde_json::to_string(&big).unwrap().len()
	);
}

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

fn assistant_text(msg: &Message) -> &str {
	let Message::Assistant(asst) = msg else {
		panic!("expected an assistant message");
	};
	asst.content
		.iter()
		.find_map(|item| item.as_text())
		.expect("expected assistant text")
}

fn make_tool_call_msg(name: &str, args: serde_json::Value) -> Message {
	use rig::message::{AssistantContent, AssistantMessage, ToolCall, ToolFunction};
	Message::Assistant(AssistantMessage::new(vec![AssistantContent::ToolCall(
		ToolCall::from_wire(
			"call_1",
			ToolFunction::new(ToolName::new(name).unwrap(), args),
		),
	)]))
}

fn assistant_tool_args(msg: &Message) -> &serde_json::Map<String, serde_json::Value> {
	use rig::message::AssistantContent;
	let Message::Assistant(asst) = msg else {
		panic!("expected an assistant message");
	};
	let AssistantContent::ToolCall(tc) = &asst.content[0] else {
		panic!("expected a tool call");
	};
	&tc.function.arguments
}

#[test]
fn compaction_mode_aliases_and_toml_overrides() {
	let aliases: &[(&str, CompactionMode)] = &[
		("off", CompactionMode::Off),
		("none", CompactionMode::Off),
		("disabled", CompactionMode::Off),
		("manual", CompactionMode::Off),
		("conservative", CompactionMode::Conservative),
		("gentle", CompactionMode::Conservative),
		("low", CompactionMode::Conservative),
		("safe", CompactionMode::Conservative),
		("balanced", CompactionMode::Balanced),
		("default", CompactionMode::Balanced),
		("normal", CompactionMode::Balanced),
		("standard", CompactionMode::Balanced),
		("aggressive", CompactionMode::Aggressive),
		("agg", CompactionMode::Aggressive),
		("high", CompactionMode::Aggressive),
		("tight", CompactionMode::Aggressive),
		("ultra", CompactionMode::Ultra),
		("max", CompactionMode::Ultra),
		("extreme", CompactionMode::Ultra),
		("maximum", CompactionMode::Ultra),
	];
	for &(raw, expected) in aliases {
		assert_eq!(CompactionMode::parse(raw), Some(expected), "{raw}");
		assert_eq!(
			CompactionMode::parse(&raw.to_ascii_uppercase()),
			Some(expected),
			"{raw} (uppercase)"
		);
	}
	assert_eq!(CompactionMode::parse("nope"), None);
	assert_eq!(
		"  AgG ".parse::<CompactionMode>().unwrap(),
		CompactionMode::Aggressive
	);
	assert_eq!(CompactionMode::Ultra.to_string(), "ultra");
	assert_eq!(CompactionMode::Balanced.as_str(), "balanced");

	#[derive(serde::Deserialize)]
	struct ConfigFile {
		compaction: CompactionConfig,
	}

	let preset: ConfigFile = toml::from_str("[compaction]\nmode = \"ultra\"\n").unwrap();
	assert_eq!(preset.compaction.mode, CompactionMode::Ultra);
	assert_eq!(preset.compaction.auto_prune_tokens, 2_500);
	assert_eq!(preset.compaction.keep_messages, 6);
	assert_eq!(preset.compaction.keep_tool_turns, 0);
	assert!(preset.compaction.compress_assistant_prose);

	let overridden: ConfigFile =
		toml::from_str("[compaction]\nmode = \"aggressive\"\nkeep_messages = 8\n").unwrap();
	assert_eq!(overridden.compaction.mode, CompactionMode::Aggressive);
	assert_eq!(overridden.compaction.keep_messages, 8);
	assert_eq!(overridden.compaction.auto_prune_tokens, 8_000);
	assert_eq!(overridden.compaction.prune_char_threshold, 120);
	assert!(overridden.compaction.compact_rollup);

	let alias: ConfigFile =
		toml::from_str("[compaction]\nmode = \"max\"\nauto_prune_tokens = 10\n").unwrap();
	assert_eq!(alias.compaction.mode, CompactionMode::Ultra);
	assert_eq!(alias.compaction.auto_prune_tokens, 500);
}

#[test]
fn runtime_config_is_sanitized_after_updates() {
	let runtime = CompactionRuntime(RwLock::new(CompactionConfig::default()));
	assert_eq!(runtime.snapshot().mode, CompactionMode::Balanced);
	let cfg = runtime.set_mode(CompactionMode::Ultra);
	assert_eq!(cfg.mode, CompactionMode::Ultra);
	assert_eq!(runtime.snapshot().auto_prune_tokens, 2_500);

	let cfg = runtime.update(|cfg| {
		cfg.auto_prune_tokens = 1;
		cfg.keep_messages = 1;
		cfg.prune_char_threshold = 1;
	});
	assert_eq!(cfg.auto_prune_tokens, 500);
	assert_eq!(cfg.keep_messages, 2);
	assert_eq!(cfg.prune_char_threshold, 20);
	assert_eq!(runtime.snapshot(), cfg);
}

fn realistic_multi_turn_history() -> Vec<Message> {
	let mut messages = vec![Message::user("implement the feature")];
	for i in 0..6 {
		let prose = format!(
			"Turn {i} analysis: {}\n```rust\nfn step_{i}_one() {{}}\nfn step_{i}_two() {{}}\nfn step_{i}_three() {{}}\n```\n{}",
			"detailed reasoning about the task ".repeat(24),
			"additional planning notes ".repeat(24)
		);
		messages.push(Message::assistant(prose));
		messages.push(make_tool_call_msg(
			"write_file",
			serde_json::json!({
				"file": format!("src/f{i}.rs"),
				"content": format!("// generated file {i}\n{}", "x".repeat(700)),
			}),
		));
		messages.push(make_tool_msg(
			"read_file",
			&format!(
				"file: src/f{i}.rs (120L)\n{}",
				format!("line {i}: qqqqqqqqqq\n").repeat(120)
			),
		));
	}
	messages
}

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
