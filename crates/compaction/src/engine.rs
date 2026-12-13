//! Pruning pass execution: protected-turn planning, in-place rewriting, and rollup.

use rig::message::{Message, ToolResult, ToolResultContent, UserContent};

use super::config::{PruneOptions, TombstoneStyle};
use super::protect::{
	FutureTurnContext, analyze_future_context, extract_file_target, is_patch_failure_text,
};
use super::render::{
	compact_tombstone, delegate_prompt_tombstone, fold_fenced_code_blocks, tail_chars,
	truncate_chars,
};
use super::stats::PruneStats;

/// Prune a slice of messages, returning a newly allocated pruned vector and statistics.
#[cfg(test)]
pub fn prune_messages(
	messages: &[Message],
	keep_recent_tool_turns: usize,
) -> (Vec<Message>, PruneStats) {
	prune_messages_with_options(messages, &PruneOptions::standard(keep_recent_tool_turns))
}

/// Prune a slice using explicit compression options.
pub fn prune_messages_with_options(
	messages: &[Message],
	opts: &PruneOptions,
) -> (Vec<Message>, PruneStats) {
	let mut cloned = messages.to_vec();
	let stats = prune_messages_in_place_with_options(&mut cloned, opts);
	(cloned, stats)
}

/// Prune messages in-place, modifying stale tool outputs directly.
#[cfg(test)]
pub fn prune_messages_in_place(
	messages: &mut [Message],
	keep_recent_tool_turns: usize,
) -> PruneStats {
	prune_messages_in_place_with_options(
		messages,
		&PruneOptions::standard(keep_recent_tool_turns),
	)
}

/// In-place pruning driven by explicit compression options.
pub fn prune_messages_in_place_with_options(
	messages: &mut [Message],
	opts: &PruneOptions,
) -> PruneStats {
	let mut stats = PruneStats::default();

	// 1. Locate all message indices that contain ToolResult items
	let mut tool_msg_indices = Vec::new();
	for (idx, msg) in messages.iter().enumerate() {
		if let Message::User { content } = msg
			&& content
				.iter()
				.any(|c| matches!(c, UserContent::ToolResult(_)))
		{
			tool_msg_indices.push(idx);
		}
	}

	// 2. Identify the cutoff index: everything at or after `cutoff_idx` is kept 100% intact
	let max_prunable_idx = if tool_msg_indices.is_empty() {
		None
	} else {
		let cutoff_pos = tool_msg_indices
			.len()
			.saturating_sub(opts.keep_recent_tool_turns);
		let prunable_msg_indices = &tool_msg_indices[..cutoff_pos];

		// 3. Prune eligible tool results in older messages, looking ahead for subsequent turns
		for &msg_idx in prunable_msg_indices {
			let future = analyze_future_context(&messages[msg_idx + 1..]);

			if let Message::User { content } = &mut messages[msg_idx] {
				for item in content.iter_mut() {
					if let UserContent::ToolResult(tr) = item {
						stats.tool_results_inspected += 1;
						prune_single_tool_result(tr, &future, &mut stats, opts);
					}
				}
			}
		}
		prunable_msg_indices.last().copied()
	};

	// 4. Prune bloated tool call arguments (e.g. multi-hundred line file bodies) in older assistant messages
	if let Some(max_prunable_idx) = max_prunable_idx {
		for msg in &mut messages[..=max_prunable_idx] {
			if let Message::Assistant(asst) = msg {
				prune_assistant_tool_calls(asst, &mut stats, opts);
			}
		}
	}

	// 5. Older assistant prose is compressed even in a conversation with no tool calls at all.
	if opts.compress_assistant_prose {
		compress_older_assistant_prose(messages, opts, &mut stats);
	}

	stats.estimated_tokens_saved = stats.chars_saved / 4;
	stats
}

/// Compute what a pruning pass would save without modifying the input.
pub fn estimate_prune_savings(messages: &[Message], opts: &PruneOptions) -> PruneStats {
	let mut cloned = messages.to_vec();
	prune_messages_in_place_with_options(&mut cloned, opts)
}

fn prune_assistant_tool_calls(
	asst: &mut rig::message::AssistantMessage,
	stats: &mut PruneStats,
	opts: &PruneOptions,
) {
	for item in &mut asst.content {
		if let rig::message::AssistantContent::ToolCall(tc) = item {
			let name = tc.function.name.as_ref();
			match name {
				"write_file" | "append_file" => {
					let file_name = tc
						.function
						.arguments
						.get("file")
						.and_then(|v| v.as_str())
						.unwrap_or("file")
						.to_owned();
					let verb = if name == "write_file" {
						"written"
					} else {
						"appended"
					};
					replace_string_arg(
						&mut tc.function.arguments,
						"content",
						opts.char_threshold,
						|s| {
							format!(
								"<file content omitted: {} lines {verb} to {file_name}>",
								s.lines().count()
							)
						},
						stats,
					);
				}
				"patch_lines" => {
					if let Some(edits_val) = tc.function.arguments.get_mut("edits")
						&& let Some(edits_arr) = edits_val.as_array_mut()
					{
						for edit in edits_arr {
							if let Some(map) = edit.as_object_mut() {
								replace_string_arg(
									map,
									"replacement",
									opts.char_threshold,
									|s| {
										format!(
											"<replacement omitted: {} lines>",
											s.lines().count()
										)
									},
									stats,
								);
								if opts.prune_extra_tool_args {
									replace_string_arg(
										map,
										"find",
										opts.char_threshold,
										|s| format!("<snippet omitted: {} chars>", s.len()),
										stats,
									);
									replace_string_arg(
										map,
										"replace",
										opts.char_threshold,
										|s| format!("<snippet omitted: {} chars>", s.len()),
										stats,
									);
								}
							}
						}
					}
				}
				"ast_query" if opts.prune_extra_tool_args => {
					replace_string_arg(
						&mut tc.function.arguments,
						"code",
						opts.char_threshold,
						|s| format!("<code omitted: {} lines>", s.lines().count()),
						stats,
					);
				}
				"sequentialthinking" if opts.prune_extra_tool_args => {
					replace_string_arg(
						&mut tc.function.arguments,
						"thought",
						opts.char_threshold,
						|s| format!("<thought omitted: {} chars>", s.len()),
						stats,
					);
				}
				"delegate_task" if opts.prune_extra_tool_args => {
					replace_string_arg(
						&mut tc.function.arguments,
						"task",
						opts.char_threshold,
						delegate_prompt_tombstone,
						stats,
					);
					if let Some(tasks_val) = tc.function.arguments.get_mut("tasks")
						&& let Some(tasks) = tasks_val.as_array_mut()
					{
						for task in tasks {
							if let Some(map) = task.as_object_mut() {
								replace_string_arg(
									map,
									"prompt",
									opts.char_threshold,
									delegate_prompt_tombstone,
									stats,
								);
							}
						}
					}
				}
				"evaluate" if opts.prune_extra_tool_args => {
					replace_string_arg(
						&mut tc.function.arguments,
						"script",
						opts.char_threshold,
						|s| format!("<script omitted: {} chars>", s.len()),
						stats,
					);
				}
				_ => {}
			}
		}
	}
}

fn replace_string_arg<F>(
	args: &mut serde_json::Map<String, serde_json::Value>,
	key: &str,
	threshold: usize,
	make_tombstone: F,
	stats: &mut PruneStats,
) where
	F: FnOnce(&str) -> String,
{
	let Some(value) = args.get_mut(key) else {
		return;
	};
	let Some(s) = value.as_str() else {
		return;
	};
	let orig_len = s.len();
	if orig_len <= threshold {
		return;
	}
	let tombstone = make_tombstone(s);
	if tombstone.len() >= orig_len {
		return;
	}
	stats.chars_saved += orig_len - tombstone.len();
	stats.tool_calls_pruned += 1;
	*value = serde_json::Value::String(tombstone);
}

fn compress_older_assistant_prose(
	messages: &mut [Message],
	opts: &PruneOptions,
	stats: &mut PruneStats,
) {
	let mut assistant_indices = Vec::new();
	for (idx, msg) in messages.iter().enumerate() {
		if let Message::Assistant(asst) = msg
			&& asst.content.iter().any(|c| {
				matches!(
					c,
					rig::message::AssistantContent::Text(t) if !t.text.trim().is_empty()
				)
			}) {
			assistant_indices.push(idx);
		}
	}
	let protected = opts
		.keep_recent_assistant_turns
		.min(assistant_indices.len());
	let cutoff = assistant_indices.len() - protected;

	for &idx in &assistant_indices[..cutoff] {
		let Message::Assistant(asst) = &mut messages[idx] else {
			continue;
		};
		for item in &mut asst.content {
			if let rig::message::AssistantContent::Text(t) = item {
				let original_len = t.text.len();
				if original_len <= opts.assistant_prose_threshold {
					continue;
				}

				let mut folded_buf: Option<String> = None;
				if t.text.contains("```") {
					let folded = fold_fenced_code_blocks(&t.text);
					if folded.len() < original_len {
						folded_buf = Some(folded);
					}
				}

				let working = folded_buf.as_deref().unwrap_or(&t.text);
				if working.len() > opts.assistant_prose_threshold {
					let minimal = opts.tombstone_style == TombstoneStyle::Minimal;
					let head = truncate_chars(working, if minimal { 80 } else { 120 });
					let compressed = if minimal {
						let omitted = working.len().saturating_sub(head.len());
						format!("{head} [+{omitted}c]")
					} else {
						let tail = tail_chars(working, 80);
						let omitted = working.len().saturating_sub(head.len() + tail.len());
						format!("{head} … [+{omitted} chars compressed] … {tail}")
					};
					if compressed.len() < working.len() {
						folded_buf = Some(compressed);
					}
				}

				if let Some(candidate) = folded_buf
					&& candidate.len() < original_len
				{
					stats.chars_saved += original_len - candidate.len();
					stats.assistant_msgs_compressed += 1;
					t.text = candidate;
				}
			}
		}
	}
}

fn prune_single_tool_result(
	tr: &mut ToolResult,
	future: &FutureTurnContext,
	stats: &mut PruneStats,
	opts: &PruneOptions,
) {
	let tool_name = tr.name.as_ref();

	for content_item in &mut tr.content {
		if let ToolResultContent::Text(t) = content_item {
			let orig_len = t.text.len();
			let first_line = t.text.lines().next().unwrap_or("").trim();
			let line_count = t.text.lines().count();
			let target_file = extract_file_target(first_line, &t.text);

			// 1. Failed edit that was resolved by a subsequent successful edit on the same file
			let failed_edit_resolved = (tool_name == "patch_lines"
				|| tool_name == "write_file"
				|| tool_name == "append_file")
				&& (tr.is_error || is_patch_failure_text(&t.text))
				&& orig_len > 60
				&& target_file.as_ref().is_some_and(|f| {
					future
						.successful_edits
						.iter()
						.any(|s| s.contains(f) || f.contains(s))
				});
			if failed_edit_resolved {
				let tombstone = match opts.tombstone_style {
					TombstoneStyle::Standard => format!(
						"[Output of '{tool_name}' error for '{f}' ({line_count}L, {orig_len} chars) pruned from history — error resolved by subsequent successful edit]",
						f = target_file.as_deref().unwrap_or("")
					),
					style => compact_tombstone(
						tool_name,
						target_file.as_deref(),
						first_line,
						line_count,
						orig_len,
						style,
						true,
					),
				};
				if tombstone.len() < orig_len {
					stats.chars_saved += orig_len - tombstone.len();
					stats.tool_results_pruned += 1;
					t.text = tombstone;
				}
				continue;
			}

			// All subsequent checks apply only to outputs exceeding the configured threshold
			if orig_len <= opts.char_threshold {
				continue;
			}

			let read_modified = (tool_name == "read_file"
				|| tool_name == "file_outline"
				|| tool_name == "ast_query")
				&& target_file.as_ref().is_some_and(|file_name| {
					future
						.modified_files
						.iter()
						.any(|f| f.contains(file_name) || file_name.contains(f))
				});
			let read_again = (tool_name == "read_file"
				|| tool_name == "file_outline"
				|| tool_name == "ast_query")
				&& target_file.as_ref().is_some_and(|file_name| {
					future
						.read_files
						.iter()
						.any(|f| f.contains(file_name) || file_name.contains(f))
				});
			let superseded_verification = (tool_name == "cargo_check"
				|| tool_name == "cargo_test"
				|| tool_name == "cargo_verify")
				&& future.has_later_verification;
			let superseded_search = (tool_name == "grep" || tool_name == "find_symbol")
				&& (future.has_later_searches || !future.modified_files.is_empty());
			let superseded =
				read_modified || read_again || superseded_verification || superseded_search;

			let tombstone = match opts.tombstone_style {
				TombstoneStyle::Standard => {
					if read_modified {
						format!(
							"[Output of '{tool_name}' for '{file_name}' ({line_count}L, {orig_len} chars) pruned from history — file was modified in subsequent turn]",
							file_name = target_file.as_deref().unwrap_or("")
						)
					} else if read_again {
						format!(
							"[Output of '{tool_name}' for '{file_name}' ({line_count}L, {orig_len} chars) pruned from history — superseded by subsequent read of the same file]",
							file_name = target_file.as_deref().unwrap_or("")
						)
					} else if superseded_verification {
						format!(
							"[Output of '{tool_name}' ({line_count}L, {orig_len} chars) pruned from history — superseded by subsequent verification pass]"
						)
					} else if superseded_search {
						format!(
							"{first_line}\n[... {} lines ({} chars) pruned from context history to conserve tokens]",
							line_count.saturating_sub(1),
							orig_len.saturating_sub(first_line.len())
						)
					} else {
						// General tool compaction: preserve first 2 lines (summary header) + tombstone notice.
						// Borrow the header lines directly instead of collecting them into a Vec and joining.
						let mut header = t.text.lines().take(2);
						let head = header.next().unwrap_or("");
						let second = header.next();
						let header_len = head.len() + second.map_or(0, |line| 1 + line.len());
						let skipped_lines = line_count.saturating_sub(2);
						let skipped_chars = orig_len.saturating_sub(header_len);
						match second {
							Some(second) => format!(
								"{head}\n{second}\n[... {skipped_lines} lines ({skipped_chars} chars) pruned from context history to conserve tokens]"
							),
							None => format!(
								"{head}\n[... {skipped_lines} lines ({skipped_chars} chars) pruned from context history to conserve tokens]"
							),
						}
					}
				}
				style => compact_tombstone(
					tool_name,
					target_file.as_deref(),
					first_line,
					line_count,
					orig_len,
					style,
					superseded,
				),
			};

			if tombstone.len() < orig_len {
				stats.chars_saved += orig_len - tombstone.len();
				stats.tool_results_pruned += 1;
				t.text = tombstone;
			}
		}
	}
}
