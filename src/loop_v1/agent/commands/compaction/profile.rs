//! Token-count parsing and compaction profile/reporting operations.

use ratatui::{
	style::Style,
	text::{Line, Span},
};
use rig::message::Message;

use crate::{
	Result,
	loop_v1::{
		agent::prune::{
			CompactionConfig, PruneOptions, PruneStats, estimate_messages_tokens,
			prune_messages_in_place_with_options,
		},
		tui::{
			InlineTui,
			theme::{ACCENT_OK, ACCENT_WARN, BRAND_CYAN, TEXT_BODY, TEXT_DIM, TEXT_MUTED},
		},
	},
};

use super::execution::{compact_messages_with_rollup_style, compact_to_token_target};

/// Parse a human-friendly token count: `8000`, `8_000`, `8k`, `8K`, `8kt`,
/// `8000t`, or fractional suffixes such as `5.5k`.
pub(in crate::loop_v1::agent) fn parse_token_count(s: &str) -> Option<usize> {
	let compact = s.trim().replace('_', "");
	let lower = compact.to_ascii_lowercase();
	let mut body = lower.as_str();
	if let Some(rest) = body.strip_suffix('t') {
		body = rest;
	}
	let multiplier = if let Some(rest) = body.strip_suffix('k') {
		body = rest;
		1_000.0
	} else {
		1.0
	};
	if body.is_empty() {
		return None;
	}
	let value: f64 = body.parse().ok()?;
	if !value.is_finite() || value < 0.0 || value > usize::MAX as f64 {
		return None;
	}
	Some((value * multiplier).round() as usize)
}

pub(super) fn parse_bool_arg(s: &str) -> Option<bool> {
	match s.trim().to_ascii_lowercase().as_str() {
		"on" | "true" | "1" | "yes" => Some(true),
		"off" | "false" | "0" | "no" => Some(false),
		_ => None,
	}
}

pub(super) fn compaction_profile_lines(
	cfg: &CompactionConfig,
	messages: &[Message],
) -> Vec<Line<'static>> {
	vec![
		Line::from(vec![
			Span::styled("profile:     ", Style::default().fg(TEXT_DIM)),
			Span::styled(
				format!(
					"{} (auto: {})",
					cfg.mode,
					if cfg.auto_enabled { "on" } else { "off" }
				),
				Style::default().fg(BRAND_CYAN),
			),
		]),
		Line::from(vec![
			Span::styled("watermarks:  ", Style::default().fg(TEXT_DIM)),
			Span::styled(
				format!(
					"prune@{} · compact@{} · {} messages · intra@{}",
					cfg.auto_prune_tokens,
					cfg.auto_compact_tokens,
					cfg.auto_compact_messages,
					cfg.intra_turn_prune_tokens
				),
				Style::default().fg(TEXT_BODY),
			),
		]),
		Line::from(vec![
			Span::styled("retention:   ", Style::default().fg(TEXT_DIM)),
			Span::styled(
				format!(
					"keep {} msgs · {} tool turns · {} chars · prose: {} · rollup: {}",
					cfg.keep_messages,
					cfg.keep_tool_turns,
					cfg.prune_char_threshold,
					if cfg.compress_assistant_prose {
						"compact"
					} else {
						"full"
					},
					if cfg.compact_rollup {
						"compact"
					} else {
						"full"
					}
				),
				Style::default().fg(TEXT_BODY),
			),
		]),
		Line::from(vec![
			Span::styled("history:     ", Style::default().fg(TEXT_DIM)),
			Span::styled(
				format!(
					"~{} tokens across {} message(s)",
					estimate_messages_tokens(messages),
					messages.len()
				),
				Style::default().fg(TEXT_MUTED),
			),
		]),
	]
}

pub(super) fn compact_and_prune_with_config(
	messages: &mut Vec<Message>,
	cfg: &CompactionConfig,
	keep: usize,
) -> (usize, usize, usize, usize, PruneStats) {
	let before = messages.len();
	let before_tok = estimate_messages_tokens(messages);
	compact_messages_with_rollup_style(messages, keep, cfg.compact_rollup);
	let stats =
		prune_messages_in_place_with_options(messages, &PruneOptions::from_config(cfg));
	let after = messages.len();
	let after_tok = estimate_messages_tokens(messages);
	(before, after, before_tok, after_tok, stats)
}

pub(super) fn compaction_result_lines(
	before: usize,
	after: usize,
	before_tok: usize,
	after_tok: usize,
	stats: &PruneStats,
	token_suffix: &str,
) -> Vec<Line<'static>> {
	let delta = if token_suffix.is_empty() {
		format!("~{} -> ~{} tokens", before_tok, after_tok)
	} else {
		format!("~{} -> ~{} tokens, {token_suffix}", before_tok, after_tok)
	};
	let mut lines = vec![
		Line::from(Span::styled(
			format!("kept {after} of {before} messages"),
			Style::default().fg(TEXT_BODY),
		)),
		Line::from(Span::styled(delta, Style::default().fg(TEXT_DIM))),
	];
	if !stats.is_empty() {
		lines.push(Line::from(Span::styled(
			stats.summary(),
			Style::default().fg(ACCENT_OK),
		)));
	}
	lines
}

pub(super) fn commit_prune_result(
	tui: &mut InlineTui,
	title: &str,
	message_count: usize,
	before_tok: usize,
	after_tok: usize,
	stats: &PruneStats,
	detail: Option<String>,
) -> Result<()> {
	let mut lines = Vec::new();
	if let Some(detail) = detail {
		lines.push(Line::from(Span::styled(
			detail,
			Style::default().fg(TEXT_DIM),
		)));
	}
	lines.push(Line::from(Span::styled(
		format!(
			"{}, {} message(s) in history",
			stats.summary(),
			message_count
		),
		Style::default().fg(TEXT_BODY),
	)));
	lines.push(Line::from(Span::styled(
		format!("~{} -> ~{} tokens", before_tok, after_tok),
		Style::default().fg(TEXT_DIM),
	)));
	tui.commit_system_note(title, lines)
}

pub(super) fn compact_to_target_and_report(
	messages: &mut Vec<Message>,
	target: usize,
	base_cfg: &CompactionConfig,
	tui: &mut InlineTui,
) -> Result<()> {
	let before = messages.len();
	let before_tok = estimate_messages_tokens(messages);
	let stats = compact_to_token_target(messages, target, base_cfg);
	let after = messages.len();
	let after_tok = estimate_messages_tokens(messages);
	let mut lines = vec![
		Line::from(Span::styled(
			format!("kept {after} of {before} messages"),
			Style::default().fg(TEXT_BODY),
		)),
		Line::from(Span::styled(
			format!(
				"~{} -> ~{} tokens (target: <= {target})",
				before_tok, after_tok
			),
			Style::default().fg(if after_tok <= target {
				ACCENT_OK
			} else {
				ACCENT_WARN
			}),
		)),
	];
	if !stats.is_empty() {
		lines.push(Line::from(Span::styled(
			stats.summary(),
			Style::default().fg(ACCENT_OK),
		)));
	}
	tui.commit_system_note("history compacted to token target", lines)
}
