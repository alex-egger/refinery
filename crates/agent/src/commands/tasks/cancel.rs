//! `/tasks cancel <id|all>`: signal one running or queued subagent, or every one of them.

use ratatui::text::Line;

use refinery_base::Result;
use refinery_tui::{FrontEnd, cards::warn};

/// Cancel by id, or everything when the target is `all`, or say what the subcommand takes.
pub(super) fn run(sub: &str, tui: &mut dyn FrontEnd) -> Result<()> {
	let target = sub.strip_prefix("cancel").unwrap_or("").trim();
	if target.eq_ignore_ascii_case("all") {
		let cnt = refinery_swarm::delegate::cancel_all_subagents();
		tui.commit_system_note(
			"subagent cancellation",
			vec![Line::from(warn(format!(
				"sent cancellation signal to {cnt} active/queued subagent(s)"
			)))],
		)?;
	} else if let Ok(id) = target.parse::<usize>() {
		let cancelled = refinery_swarm::delegate::cancel_subagent(id);
		if cancelled {
			tui.commit_system_note(
				"subagent cancellation",
				vec![Line::from(warn(format!(
					"sent cancellation signal to subagent task #{id}"
				)))],
			)?;
		} else {
			tui.commit_error(&format!("subagent task #{id} not found or not active"))?;
		}
	} else {
		tui.commit_error("usage: /tasks cancel <id> or /tasks cancel all")?;
	}
	Ok(())
}
