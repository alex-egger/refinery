//! `/tasks` and `/queue` presentation and mutation helpers.
//!
//! Submodules:
//! - [`cancel`]: `/tasks cancel <id|all>`.
//! - [`steer`]: `/tasks steer <id> <directive>`.
//! - [`show`]: `/tasks result <id>` and `/tasks show <id>`.
//! - [`list`]: the pool's counts and the table of every delegated subagent.

use std::collections::VecDeque;

use ratatui::text::Line;

use refinery_base::Result;
use refinery_tui::{
	FrontEnd,
	cards::{accent, accent_bold, body, bright, dim, err, muted},
};

use super::{parsing::SlashOutcome, summary::preview_single_line};

mod cancel;
mod list;
mod show;
mod steer;

pub(super) fn handle_tasks_command(arg: &str, tui: &mut dyn FrontEnd) -> Result<SlashOutcome> {
	let sub = arg.trim();
	if sub.starts_with("cancel") {
		cancel::run(sub, tui)?;
	} else if sub.starts_with("steer") {
		steer::run(sub, tui)?;
	} else if sub.starts_with("result") || sub.starts_with("show") {
		show::run(sub, tui)?;
	} else {
		list::run(sub, tui)?;
	}
	Ok(SlashOutcome::Continue)
}

pub(super) fn handle_queue_command(
	arg: &str,
	tui: &mut dyn FrontEnd,
	queued_prompts: &mut VecDeque<String>,
) -> Result<SlashOutcome> {
	let sub = arg.trim();
	if sub.is_empty() || sub == "list" {
		if queued_prompts.is_empty() {
			tui.commit_system_note(
				"queued prompts",
				vec![Line::from(dim(
					"queue is empty (type directives while an active turn is running to queue them)",
				))],
			)?;
		} else {
			let mut lines = Vec::new();
			for (idx, p) in queued_prompts.iter().enumerate() {
				lines.push(Line::from(vec![
					accent_bold(format!("[#{}] ", idx + 1)),
					bright(preview_single_line(p, 80)),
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
			vec![Line::from(muted(format!(
				"cleared {count} queued prompt(s)"
			)))],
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
					err("dropped: "),
					muted(preview_single_line(&dropped, 70)),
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
				Line::from(vec![accent("/queue"), body(" — list all queued prompts")]),
				Line::from(vec![
					accent("/queue drop [idx]"),
					body(" — remove the last or specified queued prompt"),
				]),
				Line::from(vec![
					accent("/queue clear"),
					body(" — remove all queued prompts"),
				]),
				Line::from(vec![
					accent("/queue edit"),
					body(" — pop latest queued prompt back into composer for editing"),
				]),
			],
		)?;
	}

	Ok(SlashOutcome::Continue)
}
