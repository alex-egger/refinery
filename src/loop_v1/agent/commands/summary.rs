//! Conversation history inspection and message summary helpers.

use ratatui::{
	style::{Modifier, Style},
	text::{Line, Span},
};
use rig::message::{AssistantContent, Message, UserContent};

use crate::{
	Result,
	loop_v1::{
		budget::active_budget,
		tui::{
			InlineTui,
			theme::{
				ACCENT_OK, ACCENT_WARN, BRAND_CYAN, BRAND_INDIGO, BRAND_VIOLET, TEXT_BODY,
				TEXT_DIM, TEXT_MUTED,
			},
		},
	},
};

use super::super::prune::{
	CompactionMode, GLOBAL_COMPACTION, PruneOptions, estimate_prune_savings,
};

pub(super) fn handle_history_command(
	arg: &str,
	tui: &mut InlineTui,
	messages: &[Message],
) -> Result<()> {
	if messages.is_empty() {
		tui.commit_system_note(
			"history (0 messages)",
			vec![Line::from(Span::styled(
				"(conversation history is empty)",
				Style::default().fg(TEXT_DIM),
			))],
		)?;
	} else if arg.eq_ignore_ascii_case("raw") {
		let raw_dump = format!("{messages:#?}");
		let lines = raw_dump
			.lines()
			.map(|l| Line::from(Span::styled(l.to_string(), Style::default().fg(TEXT_MUTED))))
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

pub(super) fn handle_context_command(
	tui: &mut InlineTui,
	messages: &[Message],
	model: &crate::loop_v1::model::ModelSpec,
) -> Result<()> {
	let est = crate::loop_v1::agent::context_estimate::estimate_context_accounting(
		messages, None, model,
	);
	let ccfg = GLOBAL_COMPACTION.snapshot();
	let soft_limit = ccfg.auto_compact_tokens;
	let active_est = estimate_prune_savings(messages, &PruneOptions::from_config(&ccfg));
	let mut ultra_opts = PruneOptions::for_mode(CompactionMode::Ultra);
	ultra_opts.keep_recent_tool_turns = 0;
	let ultra_est = estimate_prune_savings(messages, &ultra_opts);
	let pct = if soft_limit > 0 {
		(est.total_estimated_tokens as f64 / soft_limit as f64 * 100.0).round() as usize
	} else {
		0
	};

	let mut lines = Vec::new();
	lines.push(Line::from(vec![
		Span::styled("context estimate:  ", Style::default().fg(BRAND_CYAN)),
		Span::styled(
			format!(
				"~{} tokens ({} chars) [system ~{} · tools ~{} · history ~{}]",
				est.total_estimated_tokens,
				est.total_estimated_chars,
				est.system_prompt.tokens,
				est.tools.total_schema_tokens,
				est.history.total_tokens
			),
			Style::default().fg(TEXT_BODY),
		),
	]));
	lines.push(Line::from(vec![
		Span::styled("watermark limit:   ", Style::default().fg(BRAND_CYAN)),
		Span::styled(
			format!("~{soft_limit} tokens ({pct}% full before auto-compaction)"),
			Style::default().fg(if pct >= 80 { ACCENT_WARN } else { TEXT_BODY }),
		),
	]));
	lines.push(Line::from(vec![
		Span::styled("• System prompt:   ", Style::default().fg(BRAND_CYAN)),
		Span::styled(
			format!(
				"~{} tokens ({} chars) [{}]",
				est.system_prompt.tokens, est.system_prompt.chars, est.system_prompt.detail
			),
			Style::default().fg(TEXT_BODY),
		),
	]));
	lines.push(Line::from(vec![
		Span::styled("• Tool schemas:    ", Style::default().fg(BRAND_CYAN)),
		Span::styled(
			format!(
				"~{} tokens ({} bytes) across {} active tools ({} native, {} MCP · {} MCP hidden)",
				est.tools.total_schema_tokens,
				est.tools.total_schema_bytes,
				est.tools.total_active_count,
				est.tools.native_active_count,
				est.tools.mcp_active_count,
				est.tools.mcp_withheld_count,
			),
			Style::default().fg(TEXT_BODY),
		),
	]));
	lines.push(Line::from(vec![
		Span::styled("• History msgs:    ", Style::default().fg(BRAND_CYAN)),
		Span::styled(
			format!(
				"~{} tokens ({} chars) across {} message(s)",
				est.history.total_tokens, est.history.total_chars, est.history.message_count
			),
			Style::default().fg(TEXT_BODY),
		),
	]));
	lines.push(Line::from(vec![
		Span::styled("  - User prompts:  ", Style::default().fg(BRAND_VIOLET)),
		Span::styled(
			format!(
				"~{} tokens ({:.1}%)",
				est.history.user_tokens,
				if est.history.total_tokens > 0 {
					est.history.user_tokens as f64 / est.history.total_tokens as f64 * 100.0
				} else {
					0.0
				}
			),
			Style::default().fg(TEXT_MUTED),
		),
	]));
	lines.push(Line::from(vec![
		Span::styled("  - Assistant text:", Style::default().fg(BRAND_VIOLET)),
		Span::styled(
			format!(
				" ~{} tokens ({:.1}%)",
				est.history.assistant_tokens,
				if est.history.total_tokens > 0 {
					est.history.assistant_tokens as f64 / est.history.total_tokens as f64
						* 100.0
				} else {
					0.0
				}
			),
			Style::default().fg(TEXT_MUTED),
		),
	]));
	lines.push(Line::from(vec![
		Span::styled("  - Tool results:  ", Style::default().fg(BRAND_VIOLET)),
		Span::styled(
			format!(
				"~{} tokens ({:.1}%)",
				est.history.tool_tokens,
				if est.history.total_tokens > 0 {
					est.history.tool_tokens as f64 / est.history.total_tokens as f64 * 100.0
				} else {
					0.0
				}
			),
			Style::default().fg(TEXT_MUTED),
		),
	]));
	if est.tombstoned_count > 0 || est.folded_count > 0 {
		lines.push(Line::from(vec![
			Span::styled("  - Compaction:    ", Style::default().fg(BRAND_VIOLET)),
			Span::styled(
				format!(
					"{} tombstoned result(s) · {} folded block(s)",
					est.tombstoned_count, est.folded_count
				),
				Style::default().fg(TEXT_MUTED),
			),
		]));
	}
	if !est.largest_contributors.is_empty() {
		lines.push(Line::from(vec![Span::styled(
			"largest contributors:",
			Style::default().fg(BRAND_CYAN),
		)]));
		for c in &est.largest_contributors {
			let status = if c.is_tombstoned {
				" [tombstoned]"
			} else if c.is_folded {
				" [folded]"
			} else {
				""
			};
			lines.push(Line::from(vec![
				Span::styled(
					format!("  • #{:<2} {:<9} ", c.index, c.role),
					Style::default().fg(TEXT_DIM),
				),
				Span::styled(
					format!("~{:<4} tok{}", c.tokens, status),
					Style::default().fg(TEXT_BODY),
				),
				Span::styled(format!(" — {}", c.preview), Style::default().fg(TEXT_MUTED)),
			]));
		}
	}
	lines.push(Line::from(vec![
		Span::styled("compaction policy: ", Style::default().fg(BRAND_CYAN)),
		Span::styled(
			format!(
				"{} (auto: {}) · prune@{} · compact@{} · {} messages · intra@{} · keep {} msgs / {} tool turns",
				ccfg.mode,
				if ccfg.auto_enabled { "on" } else { "off" },
				ccfg.auto_prune_tokens,
				ccfg.auto_compact_tokens,
				ccfg.auto_compact_messages,
				ccfg.intra_turn_prune_tokens,
				ccfg.keep_messages,
				ccfg.keep_tool_turns
			),
			Style::default().fg(TEXT_MUTED),
		),
	]));
	lines.push(Line::from(vec![
		Span::styled("recoverable now:   ", Style::default().fg(BRAND_CYAN)),
		Span::styled(
			format!(
				"~{} tokens via `/prune` · ~{} tokens via `/prune ultra`",
				active_est.estimated_tokens_saved, ultra_est.estimated_tokens_saved
			),
			Style::default().fg(if ultra_est.estimated_tokens_saved > 0 {
				ACCENT_OK
			} else {
				TEXT_DIM
			}),
		),
	]));

	let bcfg = active_budget().snapshot();
	let tok_cap_str = bcfg
		.max_turn_tokens
		.map(|t| format!("{t} tokens"))
		.unwrap_or_else(|| "unlimited".to_string());
	let cost_cap_str = bcfg
		.max_session_cost_usd
		.map(|c| format!("${:.4} / ${c:.2}", active_budget().session_cost_usd()))
		.unwrap_or_else(|| format!("${:.4} (unlimited)", active_budget().session_cost_usd()));
	lines.push(Line::from(vec![
		Span::styled("execution budget:  ", Style::default().fg(BRAND_CYAN)),
		Span::styled(
			format!(
				"{} turns/prompt · {} turns/subagent · turn tok: {tok_cap_str} · session: {cost_cap_str}",
				bcfg.max_turns, bcfg.subagent_max_turns
			),
			Style::default().fg(TEXT_BODY),
		),
	]));
	tui.commit_system_note("context & token breakdown", lines)?;
	Ok(())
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
					("assistant", BRAND_INDIGO, preview_single_line(&text, 80))
				}
			};
			Line::from(vec![
				Span::styled(format!("#{idx:<3} "), Style::default().fg(TEXT_DIM)),
				Span::styled(
					format!("{role:<10} "),
					Style::default().fg(color).add_modifier(Modifier::BOLD),
				),
				Span::styled(detail, Style::default().fg(TEXT_BODY)),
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
