//! Conversation history inspection and message summary helpers.
//!
//! Submodules:
//! - [`context`]: the lines of the `/context` panel.

use ratatui::{
	style::{Modifier, Style},
	text::{Line, Span},
};
use rig::message::{AssistantContent, Message, UserContent};

use crate::tui::cards::{body, dim, muted};
use crate::{
	Result,
	tui::{
		InlineTui,
		theme::{ACCENT_OK, BRAND_CYAN, BRAND_VIOLET, TEXT_BRIGHT},
	},
};

use super::super::prune::{
	CompactionMode, GLOBAL_COMPACTION, PruneOptions, estimate_prune_savings,
};

mod context;

pub(super) fn handle_history_command(
	arg: &str,
	tui: &mut InlineTui,
	messages: &[Message],
) -> Result<()> {
	if messages.is_empty() {
		tui.commit_system_note(
			"history (0 messages)",
			vec![Line::from(dim("(conversation history is empty)"))],
		)?;
	} else if arg.eq_ignore_ascii_case("raw") {
		let raw_dump = format!("{messages:#?}");
		let lines = raw_dump
			.lines()
			.map(|l| Line::from(muted(l.to_string())))
			.collect();
		tui.commit_system_note(&format!("raw history ({} messages)", messages.len()), lines)?;
	} else {
		let lines = summarize_messages(messages);
		tui.commit_system_note(
			&format!(
				"history ({} messages · `/s raw` for full dump)",
				messages.len()
			),
			lines,
		)?;
	}
	Ok(())
}

/// The context breakdown: what the context holds, what compaction would save, and the budget.
pub(super) fn handle_context_command(
	tui: &mut InlineTui,
	messages: &[Message],
	model: &crate::model::ModelSpec,
) -> Result<()> {
	let est =
		crate::agent::context_estimate::estimate_context_accounting(messages, None, model);
	let ccfg = GLOBAL_COMPACTION.snapshot();
	let active_est = estimate_prune_savings(messages, &PruneOptions::from_config(&ccfg));
	let mut ultra_opts = PruneOptions::for_mode(CompactionMode::Ultra);
	ultra_opts.keep_recent_tool_turns = 0;
	let ultra_est = estimate_prune_savings(messages, &ultra_opts);

	let mut lines = context::headline_lines(&est, &ccfg);
	lines.extend(context::composition_lines(&est));
	lines.extend(context::contributor_lines(&est));
	lines.push(context::policy_line(&ccfg));
	lines.push(context::recoverable_line(&active_est, &ultra_est));
	lines.push(context::budget_line());
	tui.commit_system_note("context & token breakdown", lines)
}

fn summarize_messages(messages: &[Message]) -> Vec<Line<'static>> {
	messages
		.iter()
		.enumerate()
		.map(|(idx, msg)| {
			let (role, color, detail) = match msg {
				Message::System { content } => {
					("system", BRAND_VIOLET, preview_single_line(content, 80))
				}
				Message::User { content } => {
					let tool_results = content
						.iter()
						.filter(|c| matches!(c, UserContent::ToolResult(_)))
						.count();
					if tool_results > 0 {
						(
							"tool_res",
							ACCENT_OK,
							format!("{tool_results} tool result(s)"),
						)
					} else {
						let text = summarize_user_content(content);
						("user", BRAND_CYAN, preview_single_line(&text, 80))
					}
				}
				Message::Assistant(asst) => {
					let text = summarize_assistant_content(&asst.content);
					("assistant", TEXT_BRIGHT, preview_single_line(&text, 80))
				}
			};
			Line::from(vec![
				dim(format!("#{idx:<3} ")),
				Span::styled(
					format!("{role:<10} "),
					Style::default().fg(color).add_modifier(Modifier::BOLD),
				),
				body(detail),
			])
		})
		.collect()
}

pub(super) fn preview_single_line(s: &str, max_chars: usize) -> String {
	let single: String = s
		.lines()
		.map(str::trim)
		.filter(|l| !l.is_empty())
		.collect::<Vec<_>>()
		.join(" ↵ ");
	match single.char_indices().nth(max_chars) {
		Some((idx, _)) => format!("{}…", &single[..idx]),
		None => single,
	}
}

fn summarize_user_content<'a>(content: impl IntoIterator<Item = &'a UserContent>) -> String {
	let mut parts = Vec::new();
	for item in content {
		match item {
			UserContent::Text(t) => parts.push(t.text.clone()),
			UserContent::ToolResult(res) => parts.push(format!("[tool_result: {}]", res.name)),
			_ => parts.push("[attachment]".to_string()),
		}
	}
	parts.join(" ")
}

fn summarize_assistant_content<'a>(
	content: impl IntoIterator<Item = &'a AssistantContent>,
) -> String {
	let mut texts = Vec::new();
	let mut tools = Vec::new();
	for item in content {
		match item {
			AssistantContent::Text(t) if !t.text.trim().is_empty() => {
				texts.push(t.text.trim())
			}
			AssistantContent::ToolCall(tc) => tools.push(tc.function.name.as_ref()),
			_ => {}
		}
	}

	let mut out = String::new();
	if !tools.is_empty() {
		out.push_str(&format!("[tools: {}]", tools.join(", ")));
	}
	if !texts.is_empty() {
		if !out.is_empty() {
			out.push(' ');
		}
		out.push_str(&texts.join(" "));
	}
	if out.is_empty() {
		"(reasoning only)".to_string()
	} else {
		out
	}
}
