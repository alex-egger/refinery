//! The lines of the `/context` panel: what the context is made of, what compaction would do to
//! it, and what the execution budget allows.

use ratatui::{
	style::Style,
	text::{Line, Span},
};

use crate::context_estimate::ContextAccountingEstimate;
use refinery_base::accounting::unpriced_note;
use refinery_budget::active_budget;
use refinery_compaction::{CompactionConfig, PruneStats};
use refinery_tui::{
	cards::{accent, body, dim, muted, violet},
	theme::{ACCENT_OK, ACCENT_WARN, TEXT_BODY, TEXT_DIM},
};

/// The headline: how many tokens the context is estimated at, and how full the watermark is.
pub(super) fn headline_lines(
	est: &ContextAccountingEstimate,
	ccfg: &CompactionConfig,
) -> Vec<Line<'static>> {
	let soft_limit = ccfg.auto_compact_tokens;
	let pct = if soft_limit > 0 {
		(est.total_estimated_tokens as f64 / soft_limit as f64 * 100.0).round() as usize
	} else {
		0
	};
	vec![
		Line::from(vec![
			accent("context estimate:  "),
			body(format!(
				"~{} tokens ({} chars) [system ~{} · tools ~{} · history ~{}]",
				est.total_estimated_tokens,
				est.total_estimated_chars,
				est.system_prompt.tokens,
				est.tools.total_schema_tokens,
				est.history.total_tokens
			)),
		]),
		Line::from(vec![
			accent("watermark limit:   "),
			Span::styled(
				format!("~{soft_limit} tokens ({pct}% full before auto-compaction)"),
				Style::default().fg(if pct >= 80 { ACCENT_WARN } else { TEXT_BODY }),
			),
		]),
	]
}

/// What the context is made of, one line per part, then the history split three ways.
pub(super) fn composition_lines(est: &ContextAccountingEstimate) -> Vec<Line<'static>> {
	let mut lines = vec![
		Line::from(vec![
			accent("• System prompt:   "),
			body(format!(
				"~{} tokens ({} chars) [{}]",
				est.system_prompt.tokens, est.system_prompt.chars, est.system_prompt.detail
			)),
		]),
		Line::from(vec![
			accent("• Tool schemas:    "),
			body(format!(
				"~{} tokens ({} bytes) across {} active tools ({} native, {} MCP · {} MCP hidden)",
				est.tools.total_schema_tokens,
				est.tools.total_schema_bytes,
				est.tools.total_active_count,
				est.tools.native_active_count,
				est.tools.mcp_active_count,
				est.tools.mcp_withheld_count,
			)),
		]),
		Line::from(vec![
			accent("• History msgs:    "),
			body(format!(
				"~{} tokens ({} chars) across {} message(s)",
				est.history.total_tokens, est.history.total_chars, est.history.message_count
			)),
		]),
	];
	lines.push(share_line(
		"  - User prompts:  ",
		est.history.user_tokens,
		est.history.total_tokens,
	));
	lines.push(share_line(
		"  - Assistant text: ",
		est.history.assistant_tokens,
		est.history.total_tokens,
	));
	lines.push(share_line(
		"  - Tool results:  ",
		est.history.tool_tokens,
		est.history.total_tokens,
	));
	if est.tombstoned_count > 0 || est.folded_count > 0 {
		lines.push(Line::from(vec![
			violet("  - Compaction:    "),
			muted(format!(
				"{} tombstoned result(s) · {} folded block(s)",
				est.tombstoned_count, est.folded_count
			)),
		]));
	}
	lines
}

/// One history part's share of the history's tokens, or 0.0% when the history is empty.
fn share_line(label: &'static str, tokens: usize, total: usize) -> Line<'static> {
	let pct = if total > 0 {
		tokens as f64 / total as f64 * 100.0
	} else {
		0.0
	};
	Line::from(vec![
		violet(label),
		muted(format!("~{tokens} tokens ({pct:.1}%)")),
	])
}

/// The messages taking the most room, each marked when compaction already tombstoned or folded
/// it. Nothing at all when there is no history to rank.
pub(super) fn contributor_lines(est: &ContextAccountingEstimate) -> Vec<Line<'static>> {
	if est.largest_contributors.is_empty() {
		return Vec::new();
	}
	let mut lines = vec![Line::from(vec![accent("largest contributors:")])];
	for c in &est.largest_contributors {
		let status = if c.is_tombstoned {
			" [tombstoned]"
		} else if c.is_folded {
			" [folded]"
		} else {
			""
		};
		lines.push(Line::from(vec![
			dim(format!("  • #{:<2} {:<9} ", c.index, c.role)),
			body(format!("~{:<4} tok{status}", c.tokens)),
			muted(format!(" — {}", c.preview)),
		]));
	}
	lines
}

/// The compaction policy in force, in one line.
pub(super) fn policy_line(ccfg: &CompactionConfig) -> Line<'static> {
	Line::from(vec![
		accent("compaction policy: "),
		muted(format!(
			"{} (auto: {}) · prune@{} · compact@{} · {} messages · intra@{} · keep {} msgs / {} tool turns",
			ccfg.mode,
			if ccfg.auto_enabled { "on" } else { "off" },
			ccfg.auto_prune_tokens,
			ccfg.auto_compact_tokens,
			ccfg.auto_compact_messages,
			ccfg.intra_turn_prune_tokens,
			ccfg.keep_messages,
			ccfg.keep_tool_turns
		)),
	])
}

/// What pruning would give back right now: at the profile in force, and at `ultra`.
pub(super) fn recoverable_line(active: &PruneStats, ultra: &PruneStats) -> Line<'static> {
	Line::from(vec![
		accent("recoverable now:   "),
		Span::styled(
			format!(
				"~{} tokens via `/prune` · ~{} tokens via `/prune ultra`",
				active.estimated_tokens_saved, ultra.estimated_tokens_saved
			),
			Style::default().fg(if ultra.estimated_tokens_saved > 0 {
				ACCENT_OK
			} else {
				TEXT_DIM
			}),
		),
	])
}

/// The execution budget in force: turn limits, and whichever caps are set.
pub(super) fn budget_line() -> Line<'static> {
	let bcfg = active_budget().snapshot();
	let tok_cap_str = bcfg
		.max_turn_tokens
		.map(|t| format!("{t} tokens"))
		.unwrap_or_else(|| "unlimited".to_string());
	// The session's dollars are the calls that were priced, so the unpriced ones are said.
	let budget = active_budget();
	let spent = unpriced_note(budget.session_unpriced_requests());
	let cost_cap_str = bcfg
		.max_session_cost_usd
		.map(|c| format!("${:.4} / ${c:.2}{}", budget.session_cost_usd(), spent))
		.unwrap_or_else(|| format!("${:.4} (unlimited){}", budget.session_cost_usd(), spent));
	Line::from(vec![
		accent("execution budget:  "),
		body(format!(
			"{} turns/prompt · {} turns/subagent · turn tok: {tok_cap_str} · session: {cost_cap_str}",
			bcfg.max_turns, bcfg.subagent_max_turns
		)),
	])
}
