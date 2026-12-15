//! Compacting the history itself: down to a message count, or down to a token target.

use rig::message::Message;

use refinery_base::Result;
use refinery_compaction::CompactionConfig;
use refinery_tui::FrontEnd;

use super::super::profile::{
	compact_and_prune_with_config, compact_to_target_and_report, compaction_result_lines,
	parse_token_count,
};

/// Compact the history to `keep` messages and report what it saved, with `note` on the side.
pub(super) fn keep_messages(
	messages: &mut Vec<Message>,
	cfg: &CompactionConfig,
	keep: usize,
	note: &str,
	tui: &mut dyn FrontEnd,
) -> Result<()> {
	let (before, after, before_tok, after_tok, stats) =
		compact_and_prune_with_config(messages, cfg, keep);
	tui.commit_system_note(
		"history compacted",
		compaction_result_lines(before, after, before_tok, after_tok, &stats, note),
	)
}

/// Compact the history down to the token target `raw` names, or say why it cannot.
pub(super) fn to_target(
	raw: &str,
	messages: &mut Vec<Message>,
	cfg: &CompactionConfig,
	tui: &mut dyn FrontEnd,
) -> Result<()> {
	let raw = raw.trim();
	let Some(target) = parse_token_count(raw) else {
		tui.commit_error(&format!(
			"invalid token target '{raw}' (try `8k` or `6000t`)"
		))?;
		return Ok(());
	};
	compact_to_target_and_report(messages, target, cfg, tui)
}
