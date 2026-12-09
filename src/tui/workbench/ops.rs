//! The exact-width ops drawer built from real [`StatusSnapshot`] counts.

use ratatui::{
	style::Style,
	text::{Line, Span},
};

use crate::tui::cards::drawer;
use crate::tui::{
	state::StatusSnapshot,
	theme::{TEXT_DIM, TEXT_MUTED},
};

use super::Workbench;
use super::lines::exact_width;

/// Exact-width ops drawer using real counts from [`StatusSnapshot`]: a dim title, one
/// `label: value` row per fact, a dim rule.
pub fn build_ops_drawer(
	wb: &Workbench,
	status: &StatusSnapshot<'_>,
	width: u16,
) -> Vec<Line<'static>> {
	let w = width as usize;
	if w == 0 {
		return Vec::new();
	}
	let dim = Style::default().fg(TEXT_DIM);
	let muted = Style::default().fg(TEXT_MUTED);
	let rows = [
		(
			"ops",
			format!(
				"tab {}/{} · {} msgs · {} tools",
				wb.active_index() + 1,
				wb.tabs().len(),
				status.message_count,
				status.tool_count
			),
		),
		("shared checkout", status.workspace.to_string()),
		(
			"global budget",
			format!(
				"active session ${:.5}{} under cap · {} tok · {} verb",
				status.session_cost,
				status
					.max_session_cost_usd
					.map(|cap| format!("/${cap:.2}"))
					.unwrap_or_default(),
				status.session_tokens,
				status.verbosity.label()
			),
		),
		(
			"global swarm",
			format!(
				"{} active · {} queued · {} done subagents",
				status.active_subagents, status.queued_subagents, status.completed_subagents
			),
		),
		(
			"convoys",
			"shared durable state · /convoy list (count via host)".to_string(),
		),
	];
	let mut lines = Vec::with_capacity(rows.len() + 2);
	lines.push(exact_width(
		vec![Span::styled(" ops ", dim), drawer("F3 to close")],
		w,
	));
	for (label, value) in rows {
		lines.push(exact_width(
			vec![
				Span::styled(format!(" {label}:"), dim),
				Span::styled(format!(" {value}"), muted),
			],
			w,
		));
	}
	lines.push(exact_width(vec![drawer(" ──")], w));
	lines
}

#[cfg(test)]
mod tests;
