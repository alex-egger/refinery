//! `/tasks` and `/queue` presentation and mutation helpers.

use std::collections::VecDeque;

use ratatui::{
	style::{Modifier, Style},
	text::{Line, Span},
};

use crate::{
	Result,
	loop_v1::tui::{
		InlineTui, format_duration,
		theme::{
			ACCENT_ERR, ACCENT_OK, ACCENT_WARN, BRAND_CYAN, BRAND_INDIGO, TEXT_BODY,
			TEXT_BRIGHT, TEXT_DIM, TEXT_MUTED,
		},
	},
};

use super::{parsing::SlashOutcome, summary::preview_single_line};

pub(super) fn handle_tasks_command(arg: &str, tui: &mut InlineTui) -> Result<SlashOutcome> {
	let sub = arg.trim();
	if sub.starts_with("cancel") {
		let target = sub.strip_prefix("cancel").unwrap_or("").trim();
		if target.eq_ignore_ascii_case("all") {
			let cnt = crate::loop_v1::tools::delegate::cancel_all_subagents();
			tui.commit_system_note(
				"subagent cancellation",
				vec![Line::from(Span::styled(
					format!("sent cancellation signal to {cnt} active/queued subagent(s)"),
					Style::default().fg(ACCENT_WARN),
				))],
			)?;
		} else if let Ok(id) = target.parse::<usize>() {
			let cancelled = crate::loop_v1::tools::delegate::cancel_subagent(id);
			if cancelled {
				tui.commit_system_note(
					"subagent cancellation",
					vec![Line::from(Span::styled(
						format!("sent cancellation signal to subagent task #{id}"),
						Style::default().fg(ACCENT_WARN),
					))],
				)?;
			} else {
				tui.commit_error(&format!("subagent task #{id} not found or not active"))?;
			}
		} else {
			tui.commit_error("usage: /tasks cancel <id> or /tasks cancel all")?;
		}
		return Ok(SlashOutcome::Continue);
	}

	if sub.starts_with("steer") {
		let rest = sub.strip_prefix("steer").unwrap_or("").trim();
		let mut parts = rest.splitn(2, char::is_whitespace);
		let id_str = parts.next().unwrap_or("");
		let directive = parts.next().unwrap_or("").trim();

		if let Ok(id) = id_str.parse::<usize>()
			&& !directive.is_empty()
		{
			match crate::loop_v1::tools::delegate::steer_subagent(id, directive) {
				Ok(_) => {
					tui.commit_system_note(
						"subagent steering",
						vec![Line::from(vec![
							Span::styled(
								format!("injected steering directive to task #{id}: "),
								Style::default().fg(BRAND_CYAN).add_modifier(Modifier::BOLD),
							),
							Span::styled(
								directive.to_string(),
								Style::default().fg(TEXT_BODY),
							),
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
		return Ok(SlashOutcome::Continue);
	}

	if sub.starts_with("result") || sub.starts_with("show") {
		let rest = if sub.starts_with("result") {
			sub.strip_prefix("result").unwrap_or("").trim()
		} else {
			sub.strip_prefix("show").unwrap_or("").trim()
		};
		if let Ok(id) = rest.parse::<usize>() {
			if let Some(r) = crate::loop_v1::tools::delegate::get_subagent_record(id) {
				let mut lines = Vec::new();
				lines.push(Line::from(vec![Span::styled(
					format!(
						"Subagent #{id} [{} · {} · status: {} · turns: {}/{} · ${:.5}]",
						r.role, r.model, r.status, r.turns_used, r.max_turns, r.cost_usd
					),
					Style::default().fg(BRAND_CYAN).add_modifier(Modifier::BOLD),
				)]));
				if let Some(exhausted) = &r.budget_exhausted {
					lines.push(Line::from(vec![
						Span::styled("Budget: ", Style::default().fg(ACCENT_WARN)),
						Span::styled(exhausted.clone(), Style::default().fg(TEXT_BODY)),
					]));
				}
				lines.push(Line::from(vec![
					Span::styled("Prompt: ", Style::default().fg(TEXT_MUTED)),
					Span::styled(r.prompt, Style::default().fg(TEXT_BODY)),
				]));
				if let Some(res) = &r.result {
					lines.push(Line::from(Span::styled(
						"--- Output ---",
						Style::default().fg(ACCENT_OK),
					)));
					let line_count = res.lines().count();
					for l in res.lines().take(30) {
						lines.push(Line::from(Span::styled(
							l.to_string(),
							Style::default().fg(TEXT_BODY),
						)));
					}
					if line_count > 30 {
						lines.push(Line::from(Span::styled(
							format!("... and {} more lines", line_count - 30),
							Style::default().fg(TEXT_MUTED),
						)));
					}
				} else if let Some(err) = &r.error {
					lines.push(Line::from(vec![
						Span::styled("Error: ", Style::default().fg(ACCENT_ERR)),
						Span::styled(err.clone(), Style::default().fg(TEXT_BODY)),
					]));
				}
				tui.commit_system_note(&format!("subagent task #{id}"), lines)?;
			} else {
				tui.commit_error(&format!("subagent task #{id} not found"))?;
			}
		} else {
			tui.commit_error("usage: /tasks result <id> or /tasks show <id>")?;
		}
		return Ok(SlashOutcome::Continue);
	}

	let records = crate::loop_v1::tools::delegate::list_subagent_records();
	let active = crate::loop_v1::tools::delegate::active_subagent_count();
	let queued = crate::loop_v1::tools::delegate::queued_subagent_count();
	let completed = crate::loop_v1::tools::delegate::completed_subagent_count();
	let failed = crate::loop_v1::tools::delegate::failed_subagent_count();

	if records.is_empty() {
		tui.commit_system_note(
			"subagent tasks",
			vec![Line::from(Span::styled(
				"no subagent tasks have been delegated in this session yet",
				Style::default().fg(TEXT_DIM),
			))],
		)?;
	} else {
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
				Span::styled(
					"Pool: ",
					Style::default().fg(BRAND_CYAN).add_modifier(Modifier::BOLD),
				),
				Span::styled(
					format!(
						"{active} running · {queued} queued · {completed} completed · {failed} failed (total {})",
						records.len()
					),
					Style::default().fg(TEXT_BODY),
				),
			]),
			Line::from(vec![Span::styled(
				"ID   ROLE       MODEL             STATUS      TURNS     SPEND     DURATION   PROMPT",
				Style::default().fg(BRAND_CYAN).add_modifier(Modifier::BOLD),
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
				Span::styled(format!("{:<4} ", r.id), Style::default().fg(TEXT_MUTED)),
				Span::styled(
					format!("{:<10} ", r.role),
					Style::default().fg(BRAND_INDIGO),
				),
				Span::styled(format!("{:<17} ", r.model), Style::default().fg(TEXT_BODY)),
				Span::styled(format!("{:<11} ", r.status), stat_style),
				Span::styled(
					format!("{:<9} ", format!("{}/{}", r.turns_used, r.max_turns)),
					Style::default().fg(TEXT_MUTED),
				),
				Span::styled(
					format!("{:<9} ", format!("${:.4}", r.cost_usd)),
					Style::default().fg(ACCENT_OK),
				),
				Span::styled(
					format!(
						"{:<10} ",
						format_duration(std::time::Duration::from_millis(r.elapsed_ms))
					),
					Style::default().fg(TEXT_MUTED),
				),
				Span::styled(p_preview, Style::default().fg(TEXT_DIM)),
			]));
		}
		lines.push(Line::from(Span::styled(
			"Commands: /tasks cancel <id|all> · /tasks steer <id> <msg> · /tasks result <id> · /tasks [running|queued]",
			Style::default().fg(TEXT_DIM).add_modifier(Modifier::ITALIC),
		)));
		tui.commit_system_note("delegated subagent tasks", lines)?;
	}

	Ok(SlashOutcome::Continue)
}

pub(super) fn handle_queue_command(
	arg: &str,
	tui: &mut InlineTui,
	queued_prompts: &mut VecDeque<String>,
) -> Result<SlashOutcome> {
	let sub = arg.trim();
	if sub.is_empty() || sub == "list" {
		if queued_prompts.is_empty() {
			tui.commit_system_note(
				"queued prompts",
				vec![Line::from(Span::styled(
					"queue is empty (type directives while an active turn is running to queue them)",
					Style::default().fg(TEXT_DIM),
				))],
			)?;
		} else {
			let mut lines = Vec::new();
			for (idx, p) in queued_prompts.iter().enumerate() {
				lines.push(Line::from(vec![
					Span::styled(
						format!("[#{}] ", idx + 1),
						Style::default().fg(BRAND_CYAN).add_modifier(Modifier::BOLD),
					),
					Span::styled(preview_single_line(p, 80), Style::default().fg(TEXT_BRIGHT)),
				]));
			}
			tui.commit_system_note(
				&format!("queued prompts ({})", queued_prompts.len()),
				lines,
			)?;
		}
	} else if sub == "clear" {
		let count = queued_prompts.len();
		queued_prompts.clear();
		tui.commit_system_note(
			"queue cleared",
			vec![Line::from(Span::styled(
				format!("cleared {count} queued prompt(s)"),
				Style::default().fg(TEXT_MUTED),
			))],
		)?;
	} else if sub == "drop" || sub.starts_with("drop") {
		let target_idx = sub
			.strip_prefix("drop")
			.map(str::trim)
			.filter(|s| !s.is_empty())
			.and_then(|s| s.parse::<usize>().ok());
		let removed = match target_idx {
			Some(n) if n >= 1 && n <= queued_prompts.len() => queued_prompts.remove(n - 1),
			None => queued_prompts.pop_back(),
			_ => None,
		};
		if let Some(dropped) = removed {
			tui.commit_system_note(
				"dropped queued prompt",
				vec![Line::from(vec![
					Span::styled("dropped: ", Style::default().fg(ACCENT_ERR)),
					Span::styled(
						preview_single_line(&dropped, 70),
						Style::default().fg(TEXT_MUTED),
					),
				])],
			)?;
		} else {
			tui.commit_error("invalid queue index or queue is empty")?;
		}
	} else if sub == "edit" || sub == "pop" {
		return Ok(SlashOutcome::QueueEdit);
	} else {
		tui.commit_system_note(
			"queue usage",
			vec![
				Line::from(vec![
					Span::styled("/queue", Style::default().fg(BRAND_CYAN)),
					Span::styled(" — list all queued prompts", Style::default().fg(TEXT_BODY)),
				]),
				Line::from(vec![
					Span::styled("/queue drop [idx]", Style::default().fg(BRAND_CYAN)),
					Span::styled(
						" — remove the last or specified queued prompt",
						Style::default().fg(TEXT_BODY),
					),
				]),
				Line::from(vec![
					Span::styled("/queue clear", Style::default().fg(BRAND_CYAN)),
					Span::styled(
						" — remove all queued prompts",
						Style::default().fg(TEXT_BODY),
					),
				]),
				Line::from(vec![
					Span::styled("/queue edit", Style::default().fg(BRAND_CYAN)),
					Span::styled(
						" — pop latest queued prompt back into composer for editing",
						Style::default().fg(TEXT_BODY),
					),
				]),
			],
		)?;
	}

	Ok(SlashOutcome::Continue)
}
