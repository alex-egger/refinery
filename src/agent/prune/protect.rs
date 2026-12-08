//! Look-ahead protection analysis: which older outputs have been superseded.

use rig::message::{Message, ToolResultContent, UserContent};

#[derive(Debug, Default)]
pub(super) struct FutureTurnContext {
	pub(super) modified_files: Vec<String>,
	pub(super) read_files: Vec<String>,
	pub(super) successful_edits: Vec<String>,
	pub(super) has_later_verification: bool,
	pub(super) has_later_searches: bool,
}

pub(super) fn analyze_future_context(later_messages: &[Message]) -> FutureTurnContext {
	let mut ctx = FutureTurnContext::default();

	for later_msg in later_messages {
		match later_msg {
			Message::Assistant(asst) => {
				for item in &asst.content {
					if let rig::message::AssistantContent::ToolCall(tc) = item {
						let name = tc.function.name.as_ref();
						if name == "cargo_check"
							|| name == "cargo_test"
							|| name == "cargo_verify"
						{
							ctx.has_later_verification = true;
						}
						if name == "grep" || name == "find_symbol" {
							ctx.has_later_searches = true;
						}
						if (name == "patch_lines"
							|| name == "write_file"
							|| name == "append_file")
							&& let Some(serde_json::Value::String(f)) =
								tc.function.arguments.get("file")
						{
							ctx.modified_files.push(f.clone());
						}
						if name == "read_file" || name == "file_outline" || name == "ast_query"
						{
							if let Some(serde_json::Value::String(f)) =
								tc.function.arguments.get("file")
							{
								ctx.read_files.push(f.clone());
							}
							if let Some(serde_json::Value::Array(files)) =
								tc.function.arguments.get("files")
							{
								for f in files {
									if let serde_json::Value::String(s) = f {
										ctx.read_files.push(s.clone());
									}
								}
							}
						}
					}
				}
			}
			Message::User { content } => {
				for item in content {
					if let UserContent::ToolResult(tr) = item {
						let name = tr.name.as_ref();
						if name == "cargo_check"
							|| name == "cargo_test"
							|| name == "cargo_verify"
						{
							ctx.has_later_verification = true;
						}
						if name == "grep" || name == "find_symbol" {
							ctx.has_later_searches = true;
						}
						if let Some(content_item) = tr.content.first()
							&& let ToolResultContent::Text(t) = content_item
							&& let Some(f) = extract_file_target(&t.text, &t.text)
						{
							if name == "patch_lines"
								|| name == "write_file"
								|| name == "append_file"
							{
								ctx.modified_files.push(f.clone());
								if !tr.is_error && !is_patch_failure_text(&t.text) {
									ctx.successful_edits.push(f);
								}
							} else if name == "read_file"
								|| name == "file_outline"
								|| name == "ast_query"
							{
								ctx.read_files.push(f);
							}
						}
					}
				}
			}
			_ => {}
		}
	}

	ctx
}

pub(super) fn extract_file_target(first_line: &str, full_text: &str) -> Option<String> {
	const PREFIXES: &[&str] = &[
		"file: ",
		"file ",
		"patched: ",
		"patched ",
		"wrote: ",
		"wrote ",
		"appended: ",
		"appended ",
		"patch_lines: pre-flight check failed on ",
		"patch failed: ",
	];

	for prefix in PREFIXES {
		if let Some(rest) = first_line.strip_prefix(prefix) {
			let path = rest
				.split_whitespace()
				.next()
				.unwrap_or("")
				.trim_end_matches(':');
			if !path.is_empty() {
				return Some(path.to_string());
			}
		}
		if let Some(rest) = full_text.lines().find_map(|l| l.strip_prefix(prefix)) {
			let path = rest
				.split_whitespace()
				.next()
				.unwrap_or("")
				.trim_end_matches(':');
			if !path.is_empty() {
				return Some(path.to_string());
			}
		}
	}
	None
}

pub(super) fn is_patch_failure_text(text: &str) -> bool {
	fn contains_ascii_case_insensitive(haystack: &str, needle: &str) -> bool {
		let needle = needle.as_bytes();
		!needle.is_empty()
			&& haystack
				.as_bytes()
				.windows(needle.len())
				.any(|window| window.eq_ignore_ascii_case(needle))
	}

	contains_ascii_case_insensitive(text, "failed")
		|| contains_ascii_case_insensitive(text, "error:")
		|| contains_ascii_case_insensitive(text, "pre-flight check failed")
}
