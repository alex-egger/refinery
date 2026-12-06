//! Token accounting for conversation histories (~4 characters per token).

use rig::message::{Message, ToolResultContent, UserContent};

use crate::loop_v1::base::json_serialized_len;

/// Detailed token usage breakdown across conversation history.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ContextTokenBreakdown {
	pub total_tokens: usize,
	pub total_chars: usize,
	pub user_tokens: usize,
	pub assistant_tokens: usize,
	pub tool_tokens: usize,
	pub message_count: usize,
}

/// Compute a categorized token breakdown across user, assistant, and tool messages.
pub fn analyze_context_tokens(messages: &[Message]) -> ContextTokenBreakdown {
	let mut user_chars = 0usize;
	let mut asst_chars = 0usize;
	let mut tool_chars = 0usize;

	for msg in messages {
		match msg {
			Message::User { content } => {
				for item in content {
					match item {
						UserContent::Text(t) => user_chars += t.text.len(),
						UserContent::ToolResult(tr) => {
							for c in &tr.content {
								if let ToolResultContent::Text(t) = c {
									tool_chars += t.text.len();
								}
							}
						}
						_ => {}
					}
				}
			}
			Message::Assistant(asst) => {
				for item in &asst.content {
					match item {
						rig::message::AssistantContent::Text(t) => asst_chars += t.text.len(),
						rig::message::AssistantContent::ToolCall(tc) => {
							tool_chars += tc.function.name.len();
							tool_chars += json_serialized_len(&tc.function.arguments);
						}
						_ => {}
					}
				}
			}
			_ => {}
		}
	}

	let total_chars = user_chars + asst_chars + tool_chars;
	ContextTokenBreakdown {
		total_tokens: total_chars / 4,
		total_chars,
		user_tokens: user_chars / 4,
		assistant_tokens: asst_chars / 4,
		tool_tokens: tool_chars / 4,
		message_count: messages.len(),
	}
}

/// Rough token estimation (~4 characters per token) across a conversation history.
pub fn estimate_messages_tokens(messages: &[Message]) -> usize {
	analyze_context_tokens(messages).total_tokens
}
