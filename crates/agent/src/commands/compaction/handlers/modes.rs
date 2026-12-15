//! The compaction profile: showing it, resetting it, switching its mode, and activating one for
//! a single compaction.

use ratatui::text::Line;
use rig::message::Message;

use refinery_base::Result;
use refinery_compaction::{CompactionConfig, CompactionMode, GLOBAL_COMPACTION};
use refinery_tui::{
	FrontEnd,
	cards::{accent, body, ok},
};

use super::super::profile::{
	compact_and_prune_with_config, compact_to_target_and_report, compaction_profile_lines,
	compaction_result_lines, parse_token_count,
};
use super::compact::keep_messages;

/// Show the profile in force, against the history as it stands.
pub(super) fn show(
	cfg: &CompactionConfig,
	messages: &[Message],
	tui: &mut dyn FrontEnd,
) -> Result<()> {
	tui.commit_system_note(
		"compaction configuration",
		compaction_profile_lines(cfg, messages),
	)
}

/// Put the profile back to its defaults, and show what it is now.
pub(super) fn reset(messages: &[Message], tui: &mut dyn FrontEnd) -> Result<()> {
	GLOBAL_COMPACTION.replace(CompactionConfig::default());
	let reset_cfg = GLOBAL_COMPACTION.snapshot();
	let mut lines = vec![Line::from(ok("compaction profile reset to defaults"))];
	lines.extend(compaction_profile_lines(&reset_cfg, messages));
	tui.commit_system_note("compaction reset", lines)
}

/// Switch the persistent mode, leaving the current messages alone.
pub(super) fn set_mode(
	level: &str,
	messages: &[Message],
	tui: &mut dyn FrontEnd,
) -> Result<()> {
	let level = level.trim();
	let Some(mode) = CompactionMode::parse(level) else {
		tui.commit_error(&format!(
			"unknown compaction mode '{level}' (expected: off, conservative, balanced, aggressive, ultra)"
		))?;
		return Ok(());
	};
	let mode_cfg = GLOBAL_COMPACTION.set_mode(mode);
	let mut lines = vec![Line::from(accent(format!(
		"mode: {} (current messages untouched)",
		mode_cfg.mode
	)))];
	lines.extend(compaction_profile_lines(&mode_cfg, messages));
	tui.commit_system_note("compaction mode updated", lines)
}

/// What a bare `/c <arg>` means: a mode to switch to, a message count to keep, a token target
/// to reach, or nothing this command understands.
pub(super) fn activate(
	arg: &str,
	cfg: &CompactionConfig,
	messages: &mut Vec<Message>,
	tui: &mut dyn FrontEnd,
) -> Result<()> {
	if let Some(mode) = CompactionMode::parse(arg) {
		let mode_cfg = GLOBAL_COMPACTION.set_mode(mode);
		if mode == CompactionMode::Off {
			tui.commit_system_note(
				"auto-compaction disabled",
				vec![Line::from(body(
					"mode: off — auto-compaction disabled; compact manually with `/c <Nk>` or `/c <N>`.",
				))],
			)?;
		} else {
			let (before, after, before_tok, after_tok, stats) =
				compact_and_prune_with_config(messages, &mode_cfg, mode_cfg.keep_messages);
			let mut lines = vec![Line::from(accent(format!(
				"mode: {} (auto-compaction active)",
				mode_cfg.mode
			)))];
			lines.extend(compaction_result_lines(
				before, after, before_tok, after_tok, &stats, "",
			));
			tui.commit_system_note("compaction profile activated", lines)?;
		}
	} else if let Ok(n) = arg.parse::<usize>() {
		keep_messages(messages, cfg, n, "", tui)?;
	} else if let Some(target) = parse_token_count(arg) {
		compact_to_target_and_report(messages, target, cfg, tui)?;
	} else {
		tui.commit_error(
			"usage: /c [off|conservative|balanced|aggressive|ultra|<msgs>|<Nk>|target <tok>|mode <m>|set <k> <v>|status|reset]",
		)?;
	}
	Ok(())
}
