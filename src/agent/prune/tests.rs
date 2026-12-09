//! Unit tests covering configuration, token analysis, protection, and pruning execution.

use super::analysis::{analyze_context_tokens, estimate_messages_tokens};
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
use refinery_base::json_serialized_len;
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

mod analysis;
mod compression;
mod config;
mod rules;
mod window;
