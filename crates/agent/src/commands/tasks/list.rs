//! `/tasks`: the pool's counts and the table of subagents, newest first, filtered by status.

use ratatui::{
	style::{Modifier, Style},
	text::{Line, Span},
};

use refinery_base::Result;
use refinery_tui::{
	FrontEnd,
	cards::{accent_bold, body, dim, dim_italic, muted, ok},
	format_duration,
	theme::{ACCENT_ERR, ACCENT_OK, ACCENT_WARN, TEXT_MUTED},
};

/// The pool summary and the table, or a note when nothing has been delegated yet. `sub` filters
/// the table to `running` or `queued`; anything else shows all of it.
pub(super) fn run(sub: &str, tui: &mut dyn FrontEnd) -> Result<()> {
	let records = refinery_swarm::delegate::list_subagent_records();
	let active = refinery_swarm::delegate::active_subagent_count();
	let queued = refinery_swarm::delegate::queued_subagent_count();
	let completed = refinery_swarm::delegate::completed_subagent_count();
	let failed = refinery_swarm::delegate::failed_subagent_count();

	if records.is_empty() {
		return tui.commit_system_note(
			"subagent tasks",
			vec![Line::from(dim(
				"no subagent tasks have been delegated in this session yet",
			))],
		);
	}

	let filter = match sub {
		"running" => "running",
		"queued" => "queued",
		_ => "all",
	};
	let filtered: Vec<&_> = records
		.iter()
		.filter(|r| match filter {
			"running" => r.status == "running",
			"queued" => r.status == "queued",
			_ => true,
		})
		.collect();

	let mut lines = vec![
		Line::from(vec![
			accent_bold("Pool: "),
			body(format!(
				"{active} running · {queued} queued · {completed} completed · {failed} failed (total {})",
				records.len()
			)),
		]),
		Line::from(vec![accent_bold(
			"ID   ROLE       MODEL             STATUS      TURNS     SPEND     DURATION   PROMPT",
		)]),
	];
	for r in filtered.iter().rev().take(12) {
		let stat_style = match r.status.as_str() {
			"completed" => Style::default().fg(ACCENT_OK),
			"running" => Style::default()
				.fg(ACCENT_WARN)
				.add_modifier(Modifier::BOLD),
			"queued" => Style::default().fg(TEXT_MUTED),
			_ => Style::default().fg(ACCENT_ERR),
		};
		let p_preview = if r.prompt.chars().count() > 26 {
			format!("{}…", r.prompt.chars().take(24).collect::<String>())
		} else {
			r.prompt.clone()
		};
		lines.push(Line::from(vec![
			muted(format!("{:<4} ", r.id)),
			muted(format!("{:<10} ", r.role)),
			body(format!("{:<17} ", r.model)),
			Span::styled(format!("{:<11} ", r.status), stat_style),
			muted(format!(
				"{:<9} ",
				format!("{}/{}", r.turns_used, r.max_turns)
			)),
			ok(format!("{:<9} ", format!("${:.4}", r.cost_usd))),
			muted(format!(
				"{:<10} ",
				format_duration(std::time::Duration::from_millis(r.elapsed_ms))
			)),
			dim(p_preview),
		]));
	}
	lines.push(Line::from(dim_italic("Commands: /tasks cancel <id|all> · /tasks steer <id> <msg> · /tasks result <id> · /tasks [running|queued]")));
	tui.commit_system_note("delegated subagent tasks", lines)
}
