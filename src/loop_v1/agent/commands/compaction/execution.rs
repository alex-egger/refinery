//! Message compaction execution: clean-turn alignment and token-target reduction.

use rig::message::{Message, UserContent};

use crate::loop_v1::agent::prune::{
	CompactionConfig, CompactionMode, PruneOptions, PruneStats, estimate_messages_tokens,
	prune_messages_in_place_with_options,
};

use super::rollup::build_compaction_rollup;

/// Compacts history to approximately `keep` messages while ensuring the first kept
/// message is a genuine user prompt rather than an orphan `ToolResult`.
///
/// Retained as a compatibility wrapper for callers using the full rollup format.
#[cfg(test)]
pub(in crate::loop_v1::agent) fn compact_messages_safely(
	messages: &mut Vec<Message>,
	keep: usize,
) {
	compact_messages_with_rollup_style(messages, keep, false);
}

/// Compact history to roughly `keep` recent messages, aligning the cut to a clean
/// user turn. `keep == 0` keeps the very last clean user turn.
pub(in crate::loop_v1::agent) fn compact_messages_with_rollup_style(
	messages: &mut Vec<Message>,
	keep: usize,
	compact_rollup: bool,
) {
	let effective_keep = keep.max(1);
	if messages.len() <= effective_keep {
		return;
	}
	let target = messages.len() - effective_keep;
	let start_idx = (target..messages.len())
		.find(|&i| is_clean_user_turn_start(&messages[i]))
		.or_else(|| {
			(0..target)
				.rev()
				.find(|&i| is_clean_user_turn_start(&messages[i]))
		})
		.unwrap_or(0);

	if start_idx > 0 {
		let rollup = build_compaction_rollup(&messages[0..start_idx], compact_rollup);
		messages.drain(0..start_idx);
		if let Some(summary) = rollup {
			messages.insert(0, Message::user(summary));
		}
	}
}

fn merge_prune_stats(total: &mut PruneStats, next: &PruneStats) {
	total.tool_results_inspected = total
		.tool_results_inspected
		.saturating_add(next.tool_results_inspected);
	total.tool_results_pruned = total
		.tool_results_pruned
		.saturating_add(next.tool_results_pruned);
	total.tool_calls_pruned = total
		.tool_calls_pruned
		.saturating_add(next.tool_calls_pruned);
	total.assistant_msgs_compressed = total
		.assistant_msgs_compressed
		.saturating_add(next.assistant_msgs_compressed);
	total.chars_saved = total.chars_saved.saturating_add(next.chars_saved);
	total.estimated_tokens_saved = total
		.estimated_tokens_saved
		.saturating_add(next.estimated_tokens_saved);
}

/// Drive context below `target_tokens`: prune with the active profile, escalate to
/// in-place ultra pruning, then progressively compact message count with dense rollups.
pub(in crate::loop_v1::agent) fn compact_to_token_target(
	messages: &mut Vec<Message>,
	target_tokens: usize,
	base_cfg: &CompactionConfig,
) -> PruneStats {
	let mut stats = PruneStats::default();

	let base_opts = PruneOptions::from_config(base_cfg);
	merge_prune_stats(
		&mut stats,
		&prune_messages_in_place_with_options(messages, &base_opts),
	);
	if estimate_messages_tokens(messages) <= target_tokens {
		return stats;
	}

	let mut ultra_opts = PruneOptions::for_mode(CompactionMode::Ultra);
	ultra_opts.keep_recent_tool_turns = 0;
	merge_prune_stats(
		&mut stats,
		&prune_messages_in_place_with_options(messages, &ultra_opts),
	);
	if estimate_messages_tokens(messages) <= target_tokens {
		return stats;
	}

	let mut keep = messages.len().saturating_sub(2);
	loop {
		if messages.len() <= 1 {
			break;
		}
		let before_len = messages.len();
		compact_messages_with_rollup_style(messages, keep, true);
		if estimate_messages_tokens(messages) <= target_tokens {
			break;
		}
		if keep == 1 || messages.len() >= before_len {
			break;
		}
		keep = (keep.saturating_mul(2) / 3).max(1);
	}

	stats
}

pub(in crate::loop_v1::agent) fn is_clean_user_turn_start(msg: &Message) -> bool {
	match msg {
		Message::User { content } => {
			!content.is_empty()
				&& !content
					.iter()
					.any(|c| matches!(c, UserContent::ToolResult(_)))
		}
		_ => false,
	}
}
