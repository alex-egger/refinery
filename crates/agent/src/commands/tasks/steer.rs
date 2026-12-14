//! `/tasks steer <id> <directive>`: inject a directive into a subagent while it runs.

use ratatui::text::Line;

use refinery_base::Result;
use refinery_tui::{
	FrontEnd,
	cards::{accent_bold, body},
};

/// Steer one subagent, or say what the subcommand takes when the id or the directive is missing.
pub(super) fn run(sub: &str, tui: &mut dyn FrontEnd) -> Result<()> {
	let rest = sub.strip_prefix("steer").unwrap_or("").trim();
	let mut parts = rest.splitn(2, char::is_whitespace);
	let id_str = parts.next().unwrap_or("");
	let directive = parts.next().unwrap_or("").trim();

	if let Ok(id) = id_str.parse::<usize>()
		&& !directive.is_empty()
	{
		match refinery_swarm::delegate::steer_subagent(id, directive) {
			Ok(_) => {
				tui.commit_system_note(
					"subagent steering",
					vec![Line::from(vec![
						accent_bold(format!("injected steering directive to task #{id}: ")),
						body(directive.to_string()),
					])],
				)?;
			}
			Err(e) => {
				tui.commit_error(&format!("failed to steer subagent #{id}: {e}"))?;
			}
		}
	} else {
		tui.commit_error("usage: /tasks steer <id> <directive>")?;
	}
	Ok(())
}
