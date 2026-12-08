//! Tombstone and compressed-prose rendering helpers.

use super::config::TombstoneStyle;

pub(super) fn delegate_prompt_tombstone(s: &str) -> String {
	format!(
		"{}… <prompt omitted: {} chars>",
		truncate_chars(s, 60),
		s.len()
	)
}

/// Truncate by Unicode scalar values, never splitting a multi-byte character.
pub(super) fn truncate_chars(value: &str, max_chars: usize) -> &str {
	match value.char_indices().nth(max_chars) {
		Some((byte_idx, _)) => &value[..byte_idx],
		None => value,
	}
}

/// Keep only the last `max_chars` Unicode scalar values of `value`.
pub(super) fn tail_chars(value: &str, max_chars: usize) -> &str {
	let count = value.chars().count();
	if count <= max_chars {
		return value;
	}
	let skip = count - max_chars;
	let byte_idx = value
		.char_indices()
		.nth(skip)
		.map_or(value.len(), |(idx, _)| idx);
	&value[byte_idx..]
}

fn is_fence_line(line: &str) -> bool {
	line.trim_start().starts_with("```")
}

pub(super) fn fold_fenced_code_blocks(text: &str) -> String {
	let mut parts: Vec<String> = Vec::new();
	let mut lines = text.split('\n');
	while let Some(line) = lines.next() {
		if !is_fence_line(line) {
			parts.push(line.to_owned());
			continue;
		}

		let mut block = vec![line];
		let mut closed = false;
		for next in lines.by_ref() {
			block.push(next);
			if is_fence_line(next) {
				closed = true;
				break;
			}
		}
		if closed && block.len() >= 4 {
			parts.push(format!("[code block omitted: {} lines]", block.len()));
		} else {
			parts.extend(block.into_iter().map(str::to_owned));
		}
	}
	parts.join("\n")
}

/// Single-line tombstone used by the `Compact` and `Minimal` styles.
pub(super) fn compact_tombstone(
	tool_name: &str,
	target: Option<&str>,
	first_line: &str,
	line_count: usize,
	orig_len: usize,
	style: TombstoneStyle,
	superseded: bool,
) -> String {
	let short_head = truncate_chars(
		first_line,
		if style == TombstoneStyle::Minimal {
			48
		} else {
			88
		},
	)
	.trim_end();
	let skipped_lines = line_count.saturating_sub(1);
	let skipped_chars = orig_len.saturating_sub(first_line.len());

	if style == TombstoneStyle::Minimal {
		let head_receipt = format!("{short_head} [pruned {orig_len}c]");
		let noisy =
			short_head.is_empty() || short_head.chars().take(8).all(|c| !c.is_alphanumeric());
		if noisy {
			format!("[{tool_name}: {orig_len}c pruned]")
		} else {
			head_receipt
		}
	} else {
		let head_receipt = format!("{short_head} [+{skipped_lines}L/{skipped_chars}c pruned]");
		let suffix = if superseded { " — superseded" } else { "" };
		let detailed = match target {
			Some(target) => {
				format!("[pruned {tool_name} ({target}): {line_count}L/{orig_len}c{suffix}]")
			}
			None => format!("[pruned {tool_name}: {line_count}L/{orig_len}c{suffix}]"),
		};
		let noisy =
			short_head.is_empty() || short_head.chars().take(8).all(|c| !c.is_alphanumeric());
		if noisy || detailed.len() < head_receipt.len() {
			detailed
		} else {
			head_receipt
		}
	}
}
