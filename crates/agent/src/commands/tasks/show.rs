//! `/tasks result <id>` and `/tasks show <id>`: one subagent's record in full.

use ratatui::text::Line;

use refinery_base::Result;
use refinery_tui::{
	FrontEnd,
	cards::{accent_bold, body, err, muted, ok, warn},
};

/// Show one subagent's record: what it was asked, what it cost, and its output or its error.
pub(super) fn run(sub: &str, tui: &mut dyn FrontEnd) -> Result<()> {
	let rest = if sub.starts_with("result") {
		sub.strip_prefix("result").unwrap_or("").trim()
	} else {
		sub.strip_prefix("show").unwrap_or("").trim()
	};
	if let Ok(id) = rest.parse::<usize>() {
		if let Some(r) = refinery_swarm::delegate::get_subagent_record(id) {
			let mut lines = Vec::new();
			lines.push(Line::from(vec![accent_bold(format!(
				"Subagent #{id} [{} · {} · status: {} · turns: {}/{} · ${:.5}]",
				r.role, r.model, r.status, r.turns_used, r.max_turns, r.cost_usd
			))]));
			if let Some(exhausted) = &r.budget_exhausted {
				lines.push(Line::from(vec![warn("Budget: "), body(exhausted.clone())]));
			}
			lines.push(Line::from(vec![muted("Prompt: "), body(r.prompt)]));
			if let Some(res) = &r.result {
				lines.push(Line::from(ok("--- Output ---")));
				let line_count = res.lines().count();
				for l in res.lines().take(30) {
					lines.push(Line::from(body(l.to_string())));
				}
				if line_count > 30 {
					lines.push(Line::from(muted(format!(
						"... and {} more lines",
						line_count - 30
					))));
				}
			} else if let Some(failure) = &r.error {
				lines.push(Line::from(vec![err("Error: "), body(failure.clone())]));
			}
			tui.commit_system_note(&format!("subagent task #{id}"), lines)?;
		} else {
			tui.commit_error(&format!("subagent task #{id} not found"))?;
		}
	} else {
		tui.commit_error("usage: /tasks result <id> or /tasks show <id>")?;
	}
	Ok(())
}
