//! `/budget` command: turn, token and USD spend budget presentation and configuration.
//!
//! Submodules:
//! - [`status`]: the panel a bare `/budget` shows.
//! - [`setters`]: what each `/budget <sub> <val>` changes.

use ratatui::text::Line;

use refinery_base::Result;
use refinery_budget::{MAX_ORCHESTRATOR_TURNS_CEILING, active_budget, parse_turn_limit};
use refinery_tui::{FrontEnd, cards::ok};

mod setters;
mod status;

pub(super) fn handle_budget_command(raw_arg: &str, tui: &mut dyn FrontEnd) -> Result<()> {
	let trimmed = raw_arg.trim();
	if trimmed.is_empty() {
		tui.commit_system_note("execution & spend budget", status::lines())?;
		return Ok(());
	}

	// Shorthand: `/budget 400` sets orchestrator max_turns directly.
	if let Ok(direct_turns) = parse_turn_limit(trimmed, MAX_ORCHESTRATOR_TURNS_CEILING) {
		active_budget().update(|cfg| cfg.max_turns = direct_turns);
		tui.commit_system_note(
			"budget updated",
			vec![Line::from(ok(format!(
				"set orchestrator turn limit to {direct_turns} steps/prompt"
			)))],
		)?;
		return Ok(());
	}

	let mut parts = trimmed.splitn(2, char::is_whitespace);
	let sub = parts.next().unwrap_or("").to_ascii_lowercase();
	let val = parts.next().map(str::trim).unwrap_or("");
	setters::apply(&sub, val, tui)
}
