//! The exact-width ops drawer built from real [`StatusSnapshot`] counts.

use ratatui::{
	style::Style,
	text::{Line, Span},
};

use crate::loop_v1::tui::{
	state::StatusSnapshot,
	theme::{DRAWER_BORDER, TEXT_DIM, TEXT_MUTED},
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
		vec![
			Span::styled(" ops ", dim),
			Span::styled("F3 to close", Style::default().fg(DRAWER_BORDER)),
		],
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
	lines.push(exact_width(
		vec![Span::styled(" ──", Style::default().fg(DRAWER_BORDER))],
		w,
	));
	lines
}

#[cfg(test)]
mod tests {
	use super::super::Workbench;
	use super::*;

	#[test]
	fn ops_drawer_uses_real_counts_and_labels() {
		let wb = Workbench::new();
		let queued = Vec::new();
		let status = StatusSnapshot {
			workspace: "shared-repo",
			model: "glm",
			tool_count: 9,
			message_count: 7,
			verbosity: super::super::super::state::Verbosity::Compact,
			session_cost: 0.123,
			max_session_cost_usd: None,
			session_tokens: 512,
			session_cached_tokens: 0,
			queued_prompts: 4,
			queued_items: &queued,
			active_subagents: 2,
			queued_subagents: 5,
			completed_subagents: 8,
			unverified_files: 0,
			turn: None,
		};
		let text = build_ops_drawer(&wb, &status, 100)
			.into_iter()
			.map(|l| l.to_string())
			.collect::<String>();
		assert!(text.contains("shared checkout: shared-repo"));
		assert!(text.contains("global budget"));
		assert!(text.contains("0.12300"));
		assert!(text.contains("global swarm"));
		assert!(text.contains("convoys: shared durable state"));
		assert!(text.contains("2 active"));
		assert!(text.contains("5 queued"));
		assert!(text.contains("8 done"));
	}
}
