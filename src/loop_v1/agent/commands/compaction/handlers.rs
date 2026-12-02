//! `/compact` and `/prune` command handlers.

use ratatui::{
	style::Style,
	text::{Line, Span},
};
use rig::message::Message;

use crate::{
	Result,
	loop_v1::{
		agent::prune::{
			CompactionConfig, CompactionMode, GLOBAL_COMPACTION, PruneOptions,
			estimate_messages_tokens, prune_messages_in_place_with_options,
		},
		tui::{
			InlineTui,
			theme::{ACCENT_OK, BRAND_CYAN, TEXT_BODY},
		},
	},
};

use super::profile::{
	commit_prune_result, compact_and_prune_with_config, compact_to_target_and_report,
	compaction_profile_lines, compaction_result_lines, parse_bool_arg, parse_token_count,
};

/// Handle `/compact` (and `/c`) with profile switching, persistent settings,
/// message-count and token-target compaction.
pub(in crate::loop_v1::agent) fn handle_compact_command(
	arg: &str,
	tui: &mut InlineTui,
	messages: &mut Vec<Message>,
) -> Result<()> {
	let arg = arg.trim();
	let lower = arg.to_ascii_lowercase();
	let cfg = GLOBAL_COMPACTION.snapshot();

	match lower.as_str() {
		"" => {
			let (before, after, before_tok, after_tok, stats) =
				compact_and_prune_with_config(messages, &cfg, cfg.keep_messages);
			tui.commit_system_note(
				"history compacted",
				compaction_result_lines(
					before,
					after,
					before_tok,
					after_tok,
					&stats,
					&format!("mode: {}", cfg.mode),
				),
			)?;
		}
		"status" => {
			tui.commit_system_note(
				"compaction configuration",
				compaction_profile_lines(&cfg, messages),
			)?;
		}
		"reset" => {
			GLOBAL_COMPACTION.replace(CompactionConfig::default());
			let reset_cfg = GLOBAL_COMPACTION.snapshot();
			let mut lines = vec![Line::from(Span::styled(
				"compaction profile reset to defaults",
				Style::default().fg(ACCENT_OK),
			))];
			lines.extend(compaction_profile_lines(&reset_cfg, messages));
			tui.commit_system_note("compaction reset", lines)?;
		}
		_ if lower.starts_with("mode ") => {
			let level = arg[5..].trim();
			let Some(mode) = CompactionMode::parse(level) else {
				tui.commit_error(&format!(
					"unknown compaction mode '{level}' (expected: off, conservative, balanced, aggressive, ultra)"
				))?;
				return Ok(());
			};
			let mode_cfg = GLOBAL_COMPACTION.set_mode(mode);
			let mut lines = vec![Line::from(Span::styled(
				format!("mode: {} (current messages untouched)", mode_cfg.mode),
				Style::default().fg(BRAND_CYAN),
			))];
			lines.extend(compaction_profile_lines(&mode_cfg, messages));
			tui.commit_system_note("compaction mode updated", lines)?;
		}
		_ if lower.starts_with("set ") => {
			let mut kv = arg[4..].trim().splitn(2, char::is_whitespace);
			let key = kv.next().unwrap_or("").to_ascii_lowercase();
			let Some(val) = kv.next().map(str::trim).filter(|v| !v.is_empty()) else {
				tui.commit_error(
					"usage: /c set <key> <value> [prune_at|compact_at|intra|max_msgs|keep|keep_turns|threshold|prose|rollup|auto]",
				)?;
				return Ok(());
			};
			let mut applied = true;
			let updated = GLOBAL_COMPACTION.update(|c| match key.as_str() {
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
				"keep_turns" | "tool_turns" | "keep_tool_turns" => {
					match val.parse::<usize>() {
						Ok(v) => c.keep_tool_turns = v,
						Err(_) => applied = false,
					}
				}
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
			});
			if !applied {
				tui.commit_error(&format!(
					"invalid compaction setting '{key} {val}' (try `/c status` for available keys)"
				))?;
				return Ok(());
			}
			let mut lines = vec![Line::from(Span::styled(
				format!("{key} = {val} applied"),
				Style::default().fg(ACCENT_OK),
			))];
			lines.extend(compaction_profile_lines(&updated, messages));
			tui.commit_system_note("compaction setting updated", lines)?;
		}
		_ if lower.starts_with("target ") => {
			let raw = arg[7..].trim();
			let Some(target) = parse_token_count(raw) else {
				tui.commit_error(&format!(
					"invalid token target '{raw}' (try `8k` or `6000t`)"
				))?;
				return Ok(());
			};
			compact_to_target_and_report(messages, target, &cfg, tui)?;
		}
		_ => {
			if let Some(mode) = CompactionMode::parse(arg) {
				let mode_cfg = GLOBAL_COMPACTION.set_mode(mode);
				if mode == CompactionMode::Off {
					tui.commit_system_note(
						"auto-compaction disabled",
						vec![Line::from(Span::styled(
							"mode: off — auto-compaction disabled; compact manually with `/c <Nk>` or `/c <N>`.",
							Style::default().fg(TEXT_BODY),
						))],
					)?;
				} else {
					let (before, after, before_tok, after_tok, stats) =
						compact_and_prune_with_config(
							messages,
							&mode_cfg,
							mode_cfg.keep_messages,
						);
					let mut lines = vec![Line::from(Span::styled(
						format!("mode: {} (auto-compaction active)", mode_cfg.mode),
						Style::default().fg(BRAND_CYAN),
					))];
					lines.extend(compaction_result_lines(
						before, after, before_tok, after_tok, &stats, "",
					));
					tui.commit_system_note("compaction profile activated", lines)?;
				}
			} else if let Ok(n) = arg.parse::<usize>() {
				let (before, after, before_tok, after_tok, stats) =
					compact_and_prune_with_config(messages, &cfg, n);
				tui.commit_system_note(
					"history compacted",
					compaction_result_lines(before, after, before_tok, after_tok, &stats, ""),
				)?;
			} else if let Some(target) = parse_token_count(arg) {
				compact_to_target_and_report(messages, target, &cfg, tui)?;
			} else {
				tui.commit_error(
					"usage: /c [off|conservative|balanced|aggressive|ultra|<msgs>|<Nk>|target <tok>|mode <m>|set <k> <v>|status|reset]",
				)?;
			}
		}
	}

	Ok(())
}

/// Handle `/prune`: in-place compression without dropping messages.
pub(in crate::loop_v1::agent) fn handle_prune_command(
	arg: &str,
	tui: &mut InlineTui,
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
