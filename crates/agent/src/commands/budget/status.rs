//! The `/budget` panel: every cap in force, and how much of the session cap has been spent.

use ratatui::{
	style::Style,
	text::{Line, Span},
};

use refinery_budget::{MAX_SUBAGENT_TURNS_CEILING, active_budget};
use refinery_tui::{
	cards::{accent, body, bright_bold, dim_italic, muted},
	theme::{ACCENT_OK, ACCENT_WARN},
};

/// The panel a bare `/budget` shows: the caps in force, and the session spend against its cap.
pub(super) fn lines() -> Vec<Line<'static>> {
	let budget = active_budget();
	let cfg = budget.snapshot();
	let spent = budget.session_cost_usd();
	let tok_str = cfg
		.max_turn_tokens
		.map(|t| format!("{t} tokens"))
		.unwrap_or_else(|| "unlimited".to_string());
	let turn_cost_str = cfg
		.max_turn_cost_usd
		.map(|c| format!("${c:.4}"))
		.unwrap_or_else(|| "unlimited".to_string());
	let sess_tokens = budget.session_tokens();
	let cap_exceeded = budget.session_cap_exceeded().is_some();
	let sess_cost_str = cfg
		.max_session_cost_usd
		.map(|c| {
			let pct = ((spent / c) * 100.0).round() as usize;
			let warn = if cap_exceeded { " [EXCEEDED]" } else { "" };
			format!("${spent:.4} / ${c:.2} ({pct}% used · {sess_tokens} tok){warn}")
		})
		.unwrap_or_else(|| format!("${spent:.4} (unlimited · {sess_tokens} tok)"));
	vec![
		Line::from(vec![
			accent("orchestrator turns: "),
			bright_bold(format!("{} max tool steps / prompt", cfg.max_turns)),
		]),
		Line::from(vec![
			accent("subagent turns:     "),
			body(format!(
				"{} default max tool steps (override up to {MAX_SUBAGENT_TURNS_CEILING})",
				cfg.subagent_max_turns
			)),
		]),
		Line::from(vec![accent("per-turn tokens:    "), body(tok_str)]),
		Line::from(vec![accent("per-turn spend:     "), body(turn_cost_str)]),
		Line::from(vec![
			accent("session spend cap:  "),
			Span::styled(
				sess_cost_str,
				Style::default().fg(if cap_exceeded { ACCENT_WARN } else { ACCENT_OK }),
			),
		]),
		Line::from(vec![
			accent("soft-landing:       "),
			muted(if cfg.soft_landing {
				"enabled (reserves final tool-free synthesis turn on cap)"
			} else {
				"disabled (hard stop on budget cap)"
			}),
		]),
		Line::from(dim_italic(
			"Usage: /budget turns <N> · /budget sub-turns <N> · /budget tokens <250k|off> · /budget turn-cost <$usd|off> · /budget cost <$usd|off> · /budget reset",
		)),
	]
}
