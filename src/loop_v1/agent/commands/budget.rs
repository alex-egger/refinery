//! `/budget` command: turn, token and USD spend budget presentation and configuration.

use ratatui::{
	style::{Modifier, Style},
	text::{Line, Span},
};

use crate::{
	Result,
	loop_v1::{
		budget::{
			BudgetConfig, MAX_ORCHESTRATOR_TURNS_CEILING, MAX_SUBAGENT_TURNS_CEILING,
			active_budget, parse_token_budget, parse_turn_limit, parse_usd_budget,
		},
		tui::{
			InlineTui,
			theme::{
				ACCENT_OK, ACCENT_WARN, BRAND_CYAN, TEXT_BODY, TEXT_BRIGHT, TEXT_DIM,
				TEXT_MUTED,
			},
		},
	},
};

pub(super) fn handle_budget_command(raw_arg: &str, tui: &mut InlineTui) -> Result<()> {
	let budget = active_budget();
	let trimmed = raw_arg.trim();
	if trimmed.is_empty() {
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
		tui.commit_system_note(
			"execution & spend budget",
			vec![
				Line::from(vec![
					Span::styled("orchestrator turns: ", Style::default().fg(BRAND_CYAN)),
					Span::styled(
						format!("{} max tool steps / prompt", cfg.max_turns),
						Style::default().fg(TEXT_BRIGHT).add_modifier(Modifier::BOLD),
					),
				]),
				Line::from(vec![
					Span::styled("subagent turns:     ", Style::default().fg(BRAND_CYAN)),
					Span::styled(
						format!(
							"{} default max tool steps (override up to {MAX_SUBAGENT_TURNS_CEILING})",
							cfg.subagent_max_turns
						),
						Style::default().fg(TEXT_BODY),
					),
				]),
				Line::from(vec![
					Span::styled("per-turn tokens:    ", Style::default().fg(BRAND_CYAN)),
					Span::styled(tok_str, Style::default().fg(TEXT_BODY)),
				]),
				Line::from(vec![
					Span::styled("per-turn spend:     ", Style::default().fg(BRAND_CYAN)),
					Span::styled(turn_cost_str, Style::default().fg(TEXT_BODY)),
				]),
				Line::from(vec![
					Span::styled("session spend cap:  ", Style::default().fg(BRAND_CYAN)),
					Span::styled(
						sess_cost_str,
						Style::default().fg(if cap_exceeded { ACCENT_WARN } else { ACCENT_OK }),
					),
				]),
				Line::from(vec![
					Span::styled("soft-landing:       ", Style::default().fg(BRAND_CYAN)),
					Span::styled(
						if cfg.soft_landing {
							"enabled (reserves final tool-free synthesis turn on cap)"
						} else {
							"disabled (hard stop on budget cap)"
						},
						Style::default().fg(TEXT_MUTED),
					),
				]),
				Line::from(Span::styled(
					"Usage: /budget turns <N> · /budget sub-turns <N> · /budget tokens <250k|off> · /budget turn-cost <$usd|off> · /budget cost <$usd|off> · /budget reset",
					Style::default().fg(TEXT_DIM).add_modifier(Modifier::ITALIC),
				)),
			],
		)?;
		return Ok(());
	}

	// Shorthand: `/budget 400` sets orchestrator max_turns directly.
	if let Ok(direct_turns) = parse_turn_limit(trimmed, MAX_ORCHESTRATOR_TURNS_CEILING) {
		budget.update(|cfg| cfg.max_turns = direct_turns);
		tui.commit_system_note(
			"budget updated",
			vec![Line::from(Span::styled(
				format!("set orchestrator turn limit to {direct_turns} steps/prompt"),
				Style::default().fg(ACCENT_OK),
			))],
		)?;
		return Ok(());
	}

	let mut parts = trimmed.splitn(2, char::is_whitespace);
	let sub = parts.next().unwrap_or("").to_ascii_lowercase();
	let val = parts.next().map(str::trim).unwrap_or("");

	match sub.as_str() {
		"reset" | "default" | "unlimited" => {
			budget.replace_config(BudgetConfig::default());
			let d = BudgetConfig::default();
			tui.commit_system_note(
				"budget reset",
				vec![Line::from(Span::styled(
					format!(
						"restored defaults ({} orchestrator turns, {} subagent turns, unlimited token/spend caps)",
						d.max_turns, d.subagent_max_turns
					),
					Style::default().fg(ACCENT_OK),
				))],
			)?;
		}
		"turns" | "max-turns" | "max_turns" => match parse_turn_limit(val, MAX_ORCHESTRATOR_TURNS_CEILING) {
			Ok(n) => {
				budget.update(|cfg| cfg.max_turns = n);
				tui.commit_system_note(
					"budget updated",
					vec![Line::from(Span::styled(
						format!("set orchestrator max_turns = {n}"),
						Style::default().fg(ACCENT_OK),
					))],
				)?;
			}
			Err(e) => tui.commit_error(&e)?,
		},
		"sub-turns" | "subagent-turns" | "subagent_max_turns" => {
			match parse_turn_limit(val, MAX_SUBAGENT_TURNS_CEILING) {
				Ok(n) => {
					budget.update(|cfg| cfg.subagent_max_turns = n);
					tui.commit_system_note(
						"budget updated",
						vec![Line::from(Span::styled(
							format!("set default subagent_max_turns = {n}"),
							Style::default().fg(ACCENT_OK),
						))],
					)?;
				}
				Err(e) => tui.commit_error(&e)?,
			}
		}
		"tokens" | "turn-tokens" | "max-tokens" => match parse_token_budget(val) {
			Ok(cap) => {
				budget.update(|cfg| cfg.max_turn_tokens = cap);
				let label = cap
					.map(|t| format!("{t} tokens"))
					.unwrap_or_else(|| "unlimited".to_string());
				tui.commit_system_note(
					"budget updated",
					vec![Line::from(Span::styled(
						format!("set per-turn token budget = {label}"),
						Style::default().fg(ACCENT_OK),
					))],
				)?;
			}
			Err(e) => tui.commit_error(&e)?,
		},
		"turn-cost" | "run-cost" => match parse_usd_budget(val) {
			Ok(cap) => {
				budget.update(|cfg| cfg.max_turn_cost_usd = cap);
				let label = cap
					.map(|c| format!("${c:.4}"))
					.unwrap_or_else(|| "unlimited".to_string());
				tui.commit_system_note(
					"budget updated",
					vec![Line::from(Span::styled(
						format!("set per-turn USD spend cap = {label}"),
						Style::default().fg(ACCENT_OK),
					))],
				)?;
			}
			Err(e) => tui.commit_error(&e)?,
		},
		"cost" | "session-cost" | "spend" => match parse_usd_budget(val) {
			Ok(cap) => {
				budget.update(|cfg| cfg.max_session_cost_usd = cap);
				let label = cap
					.map(|c| format!("${c:.2}"))
					.unwrap_or_else(|| "unlimited".to_string());
				tui.commit_system_note(
					"budget updated",
					vec![Line::from(Span::styled(
						format!("set session USD spend cap = {label}"),
						Style::default().fg(ACCENT_OK),
					))],
				)?;
			}
			Err(e) => tui.commit_error(&e)?,
		},
		"soft-landing" | "soft_landing" | "synthesis" => match val.to_ascii_lowercase().as_str() {
			"on" | "true" | "1" | "yes" => {
				budget.update(|cfg| cfg.soft_landing = true);
				tui.commit_system_note(
					"budget updated",
					vec![Line::from(Span::styled(
						"enabled soft-landing synthesis turn on budget exhaustion",
						Style::default().fg(ACCENT_OK),
					))],
				)?;
			}
			"off" | "false" | "0" | "no" => {
				budget.update(|cfg| cfg.soft_landing = false);
				tui.commit_system_note(
					"budget updated",
					vec![Line::from(Span::styled(
						"disabled soft-landing (runs will stop immediately on budget ceiling)",
						Style::default().fg(ACCENT_WARN),
					))],
				)?;
			}
			_ => tui.commit_error("usage: /budget soft-landing <on|off>")?,
		},
		_ => tui.commit_error(
			"usage: /budget [turns <N> | sub-turns <N> | tokens <250k|off> | turn-cost <$usd|off> | cost <$usd|off> | soft-landing <on|off> | reset]",
		)?,
	}

	Ok(())
}
