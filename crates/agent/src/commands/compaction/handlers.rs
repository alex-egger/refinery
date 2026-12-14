//! `/compact` and `/prune` command handlers.
//!
//! Submodules:
//! - [`compact`]: compacting the history to a message count or a token target.
//! - [`modes`]: showing, resetting, switching and activating the compaction profile.
//! - [`settings`]: `/c set <key> <value>`, one persistent setting at a time.

use rig::message::Message;

use refinery_base::Result;
use refinery_compaction::{
	CompactionMode, GLOBAL_COMPACTION, PruneOptions, estimate_messages_tokens,
	prune_messages_in_place_with_options,
};
use refinery_tui::FrontEnd;

use super::profile::commit_prune_result;

mod compact;
mod modes;
mod settings;

/// Handle `/compact` (and `/c`) with profile switching, persistent settings,
/// message-count and token-target compaction.
pub(crate) fn handle_compact_command(
	arg: &str,
	tui: &mut dyn FrontEnd,
	messages: &mut Vec<Message>,
) -> Result<()> {
	let arg = arg.trim();
	let lower = arg.to_ascii_lowercase();
	let cfg = GLOBAL_COMPACTION.snapshot();

	match lower.as_str() {
		"" => compact::keep_messages(
			messages,
			&cfg,
			cfg.keep_messages,
			&format!("mode: {}", cfg.mode),
			tui,
		)?,
		"status" => modes::show(&cfg, messages, tui)?,
		"reset" => modes::reset(messages, tui)?,
		_ if lower.starts_with("mode ") => modes::set_mode(&arg[5..], messages, tui)?,
		_ if lower.starts_with("set ") => settings::apply(arg, messages, tui)?,
		_ if lower.starts_with("target ") => {
			compact::to_target(&arg[7..], messages, &cfg, tui)?
		}
		_ => modes::activate(arg, &cfg, messages, tui)?,
	}

	Ok(())
}

/// Handle `/prune`: in-place compression without dropping messages.
pub(crate) fn handle_prune_command(
	arg: &str,
	tui: &mut dyn FrontEnd,
	messages: &mut [Message],
) -> Result<()> {
	let arg = arg.trim();
	let cfg = GLOBAL_COMPACTION.snapshot();
	let before_tok = estimate_messages_tokens(messages);

	let (opts, detail) = if arg.is_empty() {
		(PruneOptions::from_config(&cfg), None)
	} else if arg.eq_ignore_ascii_case("all") {
		let mut opts = PruneOptions::for_mode(CompactionMode::Ultra);
		opts.keep_recent_tool_turns = 0;
		opts.keep_recent_assistant_turns = 0;
		(
			opts,
			Some("one-shot: maximum in-place compression (all messages retained)".to_string()),
		)
	} else if let Some(mode) = CompactionMode::parse(arg) {
		if mode == CompactionMode::Off {
			tui.commit_error(
				"`/prune off` is not meaningful — use `/c off` to disable auto-compaction",
			)?;
			return Ok(());
		}
		(
			PruneOptions::for_mode(mode),
			Some(format!(
				"one-shot profile: {mode} (persistent profile unchanged)"
			)),
		)
	} else if let Ok(keep_turns) = arg.parse::<usize>() {
		let mut opts = PruneOptions::from_config(&cfg);
		opts.keep_recent_tool_turns = keep_turns;
		(
			opts,
			Some(format!("one-shot: keep {keep_turns} recent tool turn(s)")),
		)
	} else {
		tui.commit_error(
			"usage: /prune [0..N | aggressive | ultra | all | balanced | conservative]",
		)?;
		return Ok(());
	};

	let stats = prune_messages_in_place_with_options(messages, &opts);
	let after_tok = estimate_messages_tokens(messages);
	let title = if arg.is_empty() {
		"context pruned"
	} else {
		"context pruned (one-shot)"
	};
	commit_prune_result(
		tui,
		title,
		messages.len(),
		before_tok,
		after_tok,
		&stats,
		detail,
	)
}
