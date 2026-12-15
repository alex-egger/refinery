//! What `/budget <sub> <val>` changes: one cap at a time, each saying what it set or why it
//! could not.

use ratatui::text::Line;

use refinery_base::Result;
use refinery_budget::{
	BudgetConfig, MAX_ORCHESTRATOR_TURNS_CEILING, MAX_SUBAGENT_TURNS_CEILING, active_budget,
	parse_token_budget, parse_turn_limit, parse_usd_budget,
};
use refinery_tui::{
	FrontEnd,
	cards::{ok, warn},
};

/// Apply one subcommand, or say what the command takes when `sub` is not one of them.
pub(super) fn apply(sub: &str, val: &str, tui: &mut dyn FrontEnd) -> Result<()> {
	match sub {
		"reset" | "default" | "unlimited" => reset(tui),
		"turns" | "max-turns" | "max_turns" => set_turns(val, tui),
		"sub-turns" | "subagent-turns" | "subagent_max_turns" => set_sub_turns(val, tui),
		"tokens" | "turn-tokens" | "max-tokens" => set_tokens(val, tui),
		"turn-cost" | "run-cost" => set_turn_cost(val, tui),
		"cost" | "session-cost" | "spend" => set_session_cost(val, tui),
		"soft-landing" | "soft_landing" | "synthesis" => set_soft_landing(val, tui),
		_ => tui.commit_error(
			"usage: /budget [turns <N> | sub-turns <N> | tokens <250k|off> | turn-cost <$usd|off> | cost <$usd|off> | soft-landing <on|off> | reset]",
		),
	}
}

fn reset(tui: &mut dyn FrontEnd) -> Result<()> {
	active_budget().replace_config(BudgetConfig::default());
	let d = BudgetConfig::default();
	tui.commit_system_note(
		"budget reset",
		vec![Line::from(ok(format!(
			"restored defaults ({} orchestrator turns, {} subagent turns, unlimited token/spend caps)",
			d.max_turns, d.subagent_max_turns
		)))],
	)
}

fn set_turns(val: &str, tui: &mut dyn FrontEnd) -> Result<()> {
	match parse_turn_limit(val, MAX_ORCHESTRATOR_TURNS_CEILING) {
		Ok(n) => {
			active_budget().update(|cfg| cfg.max_turns = n);
			tui.commit_system_note(
				"budget updated",
				vec![Line::from(ok(format!("set orchestrator max_turns = {n}")))],
			)
		}
		Err(e) => tui.commit_error(&e.to_string()),
	}
}

fn set_sub_turns(val: &str, tui: &mut dyn FrontEnd) -> Result<()> {
	match parse_turn_limit(val, MAX_SUBAGENT_TURNS_CEILING) {
		Ok(n) => {
			active_budget().update(|cfg| cfg.subagent_max_turns = n);
			tui.commit_system_note(
				"budget updated",
				vec![Line::from(ok(format!(
					"set default subagent_max_turns = {n}"
				)))],
			)
		}
		Err(e) => tui.commit_error(&e.to_string()),
	}
}

fn set_tokens(val: &str, tui: &mut dyn FrontEnd) -> Result<()> {
	match parse_token_budget(val) {
		Ok(cap) => {
			active_budget().update(|cfg| cfg.max_turn_tokens = cap);
			let label = cap
				.map(|t| format!("{t} tokens"))
				.unwrap_or_else(|| "unlimited".to_string());
			tui.commit_system_note(
				"budget updated",
				vec![Line::from(ok(format!(
					"set per-turn token budget = {label}"
				)))],
			)
		}
		Err(e) => tui.commit_error(&e.to_string()),
	}
}

fn set_turn_cost(val: &str, tui: &mut dyn FrontEnd) -> Result<()> {
	match parse_usd_budget(val) {
		Ok(cap) => {
			active_budget().update(|cfg| cfg.max_turn_cost_usd = cap);
			let label = cap
				.map(|c| format!("${c:.4}"))
				.unwrap_or_else(|| "unlimited".to_string());
			tui.commit_system_note(
				"budget updated",
				vec![Line::from(ok(format!(
					"set per-turn USD spend cap = {label}"
				)))],
			)
		}
		Err(e) => tui.commit_error(&e.to_string()),
	}
}

fn set_session_cost(val: &str, tui: &mut dyn FrontEnd) -> Result<()> {
	match parse_usd_budget(val) {
		Ok(cap) => {
			active_budget().update(|cfg| cfg.max_session_cost_usd = cap);
			let label = cap
				.map(|c| format!("${c:.2}"))
				.unwrap_or_else(|| "unlimited".to_string());
			tui.commit_system_note(
				"budget updated",
				vec![Line::from(ok(format!(
					"set session USD spend cap = {label}"
				)))],
			)
		}
		Err(e) => tui.commit_error(&e.to_string()),
	}
}

fn set_soft_landing(val: &str, tui: &mut dyn FrontEnd) -> Result<()> {
	match val.to_ascii_lowercase().as_str() {
		"on" | "true" | "1" | "yes" => {
			active_budget().update(|cfg| cfg.soft_landing = true);
			tui.commit_system_note(
				"budget updated",
				vec![Line::from(ok(
					"enabled soft-landing synthesis turn on budget exhaustion",
				))],
			)
		}
		"off" | "false" | "0" | "no" => {
			active_budget().update(|cfg| cfg.soft_landing = false);
			tui.commit_system_note(
				"budget updated",
				vec![Line::from(warn(
					"disabled soft-landing (runs will stop immediately on budget ceiling)",
				))],
			)
		}
		_ => tui.commit_error("usage: /budget soft-landing <on|off>"),
	}
}
