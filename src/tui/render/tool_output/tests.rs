use super::*;
use crate::tui::render::truncate_styled_lines;
use serde_json::json;

#[test]
fn format_json_expands_multiline_strings_and_truncates_cleanly() {
	let val = json!({
		"ok": true,
		"preview": "1#aa|fn a() {}\n2#bb|fn b() {}"
	});
	let mut out = Vec::new();
	format_json_value(&val, 0, &mut out);
	assert!(out.len() >= 4);

	let capped = truncate_styled_lines(out, 2);
	assert_eq!(capped.len(), 3);
}

#[test]
fn plain_text_tool_envelopes_highlight_headers_and_anchors() {
	let content = vec![rig::message::ToolResultContent::text(
		"file: src/lib.rs (lines 1..2 of 15)\n1#aa|pub mod agent;  [#[attr] 1#aa]\n...",
	)];
	let rendered = format_tool_result_lines(&content);
	assert_eq!(rendered.len(), 3);
}

#[test]
fn compact_summary_keeps_a_batch_of_subtasks_readable() {
	let val = json!({"tasks": [
		{"prompt": "Map src/tui: list each module and one line on what it owns", "role": "research"},
		{"prompt": "Map src/swarm: list each module", "role": "research"},
		{"prompt": "Map src/tools: list each module", "role": "research"}
	]});
	let summary = compact_json_summary(&val, 220);
	assert!(
		summary.contains("Map src/tools: list each mod…"),
		"{summary}"
	);
	assert!(summary.contains("role: \"research\""));
	assert!(summary.len() <= 221, "{summary}");
	assert_eq!(compact_json_summary(&json!("a\nb"), 60), "\"a…\"");
}

#[test]
fn diagnostics_swap_the_glyphs_tools_print_for_ones_every_font_has() {
	let content = vec![rig::message::ToolResultContent::text(
		"✗ error: could not compile\n⚠ warning: unused variable",
	)];
	let rendered = format_tool_result_lines(&content);
	assert_eq!(rendered[0].to_string(), "× error: could not compile");
	assert_eq!(rendered[1].to_string(), "▲ warning: unused variable");
}
