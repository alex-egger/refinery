//! Context-window watermark enforcement between turns.

use ratatui::text::Line;
use rig::message::Message;

use crate::commands;
use refinery_base::Result;
use refinery_tui::FrontEnd;
use refinery_tui::cards::muted;

/// Compact or prune conversation history when it crosses configured context watermarks.
///
/// Called immediately before starting a turn so every prompt sees a bounded context.
pub(super) fn enforce_context_watermarks(
	messages: &mut Vec<Message>,
	tui: &mut dyn FrontEnd,
) -> Result<()> {
	let cfg = refinery_compaction::GLOBAL_COMPACTION.snapshot();
	if !cfg.auto_enabled {
		return Ok(());
	}

	let est_tokens = refinery_compaction::estimate_messages_tokens(messages);
	if est_tokens >= cfg.auto_compact_tokens || messages.len() >= cfg.auto_compact_messages {
		let before = messages.len();
		commands::compact_messages_with_rollup_style(
			messages,
			cfg.keep_messages,
			cfg.compact_rollup,
		);
		let stats = refinery_compaction::prune_messages_in_place_with_options(
			messages,
			&refinery_compaction::PruneOptions::from_config(&cfg),
		);
		let after = messages.len();
		let prune_note = if !stats.is_empty() {
			format!(" ({})", stats.summary())
		} else {
			String::new()
		};
		tui.commit_system_note(
			&format!("auto-compact ({})", cfg.mode),
			vec![Line::from(muted(format!(
				"context reached ~{est_tokens} tokens — compacted {before} -> {after} messages{prune_note}"
			)))],
		)?;
	} else if est_tokens >= cfg.auto_prune_tokens {
		let stats = refinery_compaction::prune_messages_in_place_with_options(
			messages,
			&refinery_compaction::PruneOptions::from_config(&cfg),
		);
		if !stats.is_empty() {
			tui.commit_system_note(
				&format!("auto-prune ({})", cfg.mode),
				vec![Line::from(muted(format!(
					"context reached ~{est_tokens} tokens — {}",
					stats.summary()
				)))],
			)?;
		}
	}

	Ok(())
}
