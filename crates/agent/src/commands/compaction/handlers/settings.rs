//! `/c set <key> <value>`: one persistent compaction setting, and what to say when it does not
//! take.

use ratatui::text::Line;
use rig::message::Message;

use refinery_base::Result;
use refinery_compaction::{CompactionConfig, GLOBAL_COMPACTION};
use refinery_tui::{FrontEnd, cards::ok};

use super::super::profile::{compaction_profile_lines, parse_bool_arg, parse_token_count};

/// Apply the setting `arg` names, where `arg` is the whole `/c set <key> <value>` tail. An
/// unknown key or a value that does not parse is an error, and nothing is written.
pub(super) fn apply(arg: &str, messages: &[Message], tui: &mut dyn FrontEnd) -> Result<()> {
	let mut kv = arg[4..].trim().splitn(2, char::is_whitespace);
	let key = kv.next().unwrap_or("").to_ascii_lowercase();
	let Some(val) = kv.next().map(str::trim).filter(|v| !v.is_empty()) else {
		tui.commit_error(
			"usage: /c set <key> <value> [prune_at|compact_at|intra|max_msgs|keep|keep_turns|threshold|prose|rollup|auto]",
		)?;
		return Ok(());
	};
	let mut applied = true;
	let updated = GLOBAL_COMPACTION.update(|c| applied = apply_setting(c, &key, val));
	if !applied {
		tui.commit_error(&format!(
			"invalid compaction setting '{key} {val}' (try `/c status` for available keys)"
		))?;
		return Ok(());
	}
	let mut lines = vec![Line::from(ok(format!("{key} = {val} applied")))];
	lines.extend(compaction_profile_lines(&updated, messages));
	tui.commit_system_note("compaction setting updated", lines)
}

/// Write `val` to the setting `key` names on `c`. `false` when the key is unknown or the value
/// does not parse, in which case nothing is written.
fn apply_setting(c: &mut CompactionConfig, key: &str, val: &str) -> bool {
	let mut applied = true;
	match key {
		"prune_at" | "auto_prune" | "prune_tokens" => match parse_token_count(val) {
			Some(v) => c.auto_prune_tokens = v,
			None => applied = false,
		},
		"compact_at" | "watermark" | "auto_compact" | "compact_tokens" => {
			match parse_token_count(val) {
				Some(v) => c.auto_compact_tokens = v,
				None => applied = false,
			}
		}
		"intra" | "intra_tokens" | "intra_turn" => match parse_token_count(val) {
			Some(v) => c.intra_turn_prune_tokens = v,
			None => applied = false,
		},
		"max_msgs" | "compact_msgs" | "auto_msgs" => match val.parse::<usize>() {
			Ok(v) => c.auto_compact_messages = v,
			Err(_) => applied = false,
		},
		"keep" | "keep_msgs" | "keep_messages" => match val.parse::<usize>() {
			Ok(v) => c.keep_messages = v,
			Err(_) => applied = false,
		},
		"keep_turns" | "tool_turns" | "keep_tool_turns" => match val.parse::<usize>() {
			Ok(v) => c.keep_tool_turns = v,
			Err(_) => applied = false,
		},
		"threshold" | "chars" | "char_threshold" => match val.parse::<usize>() {
			Ok(v) => c.prune_char_threshold = v,
			Err(_) => applied = false,
		},
		"prose" | "compress_prose" => match parse_bool_arg(val) {
			Some(v) => c.compress_assistant_prose = v,
			None => applied = false,
		},
		"rollup" | "compact_rollup" => match val.to_ascii_lowercase().as_str() {
			"compact" => c.compact_rollup = true,
			"full" => c.compact_rollup = false,
			other => match parse_bool_arg(other) {
				Some(v) => c.compact_rollup = v,
				None => applied = false,
			},
		},
		"auto" | "enabled" => match parse_bool_arg(val) {
			Some(v) => c.auto_enabled = v,
			None => applied = false,
		},
		_ => applied = false,
	}
	applied
}
