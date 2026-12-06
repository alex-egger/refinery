//! Honest local context token accounting across system prompt, tool schemas, and history.

use rig::message::{AssistantContent, Message, ToolResultContent, UserContent};

use crate::loop_v1::{
	SYSTEM_PROMPT,
	agent::prune::{ContextTokenBreakdown, analyze_context_tokens},
	budget::active_budget,
	catalog::{
		ToolSchemaCostEstimate, estimate_active_tools_schema_cost,
		root_allowed_tool_names_for_model,
	},
	mcp::root_mcp_exposure,
	model::ModelSpec,
	swarm::{orchestrator_system_prompt, swarm_config_snapshot},
	tools::workspace::current_task_context,
};

/// Breakdown of the assembled system prompt size and token estimate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemPromptCostEstimate {
	pub chars: usize,
	pub tokens: usize,
	pub detail: String,
}

/// Compute the actual assembled system prompt size including active contracts and notices.
pub fn estimate_system_prompt_cost() -> SystemPromptCostEstimate {
	let swarm_cfg = swarm_config_snapshot();
	let base_prompt = orchestrator_system_prompt(SYSTEM_PROMPT, &swarm_cfg);
	let mut total_chars = base_prompt.len();
	let mut details = vec![format!("preamble ({})", swarm_cfg.mode.as_str())];

	if let Some(ctx) = current_task_context() {
		let mut contract_chars = 0;
		if let Some(envelope) = &ctx.autonomy
			&& let Some(turns) = envelope.max_turns
		{
			contract_chars += turns.to_string().len() + 32;
		}
		if let Some(policy) = &ctx.tool_policy {
			contract_chars += policy.native_tools.as_ref().map_or(0, |l| l.len() * 16);
			contract_chars += policy.mcp_tools.as_ref().map_or(0, |l| l.len() * 16);
		}
		if contract_chars > 0 {
			total_chars += contract_chars;
			details.push("task envelope".to_string());
		}
	}

	if let Some(note) = active_budget().last_exhausted_note() {
		total_chars += note.len();
		details.push("budget notice".to_string());
	}

	let tokens = total_chars / 4;
	let detail = details.join(" + ");

	SystemPromptCostEstimate {
		chars: total_chars,
		tokens,
		detail,
	}
}

/// Single large item in conversation history contributing to context pressure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryContributor {
	pub index: usize,
	pub role: &'static str,
	pub chars: usize,
	pub tokens: usize,
	pub preview: String,
	pub is_tombstoned: bool,
	pub is_folded: bool,
}

/// Full honest local accounting of the active context window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextAccountingEstimate {
	pub system_prompt: SystemPromptCostEstimate,
	pub tools: ToolSchemaCostEstimate,
	pub history: ContextTokenBreakdown,
	pub tombstoned_count: usize,
	pub folded_count: usize,
	pub largest_contributors: Vec<HistoryContributor>,
	pub total_estimated_tokens: usize,
	pub total_estimated_chars: usize,
}

/// Check whether a text slice contains compaction tombstone markers.
pub fn is_tombstone_text(s: &str) -> bool {
	s.contains("[Output of '")
		|| s.contains("pruned from history")
		|| s.contains("[pruned]")
		|| s.contains("… [pruned] …")
}

/// Check whether a text slice contains folded code block or prose markers.
pub fn is_folded_text(s: &str) -> bool {
	s.contains("[code block folded")
		|| s.contains("chars compressed]")
		|| (s.contains("[+") && s.ends_with("c]"))
}

/// Analyze context accounting for the active session or an explicit tool override.
pub fn estimate_context_accounting(
	messages: &[Message],
	override_active_tools: Option<&[String]>,
	model: &ModelSpec,
) -> ContextAccountingEstimate {
	let system_prompt = estimate_system_prompt_cost();

	let active_tools = match override_active_tools {
		Some(tools) => tools.to_vec(),
		None => active_budget().effective_active_tools().unwrap_or_else(|| {
			let swarm_cfg = swarm_config_snapshot();
			let root_mcp = root_mcp_exposure();
			root_allowed_tool_names_for_model(swarm_cfg.mode, &swarm_cfg, &root_mcp, model)
		}),
	};

	let tools = estimate_active_tools_schema_cost(&active_tools);
	let history = analyze_context_tokens(messages);

	let mut tombstoned_count = 0;
	let mut folded_count = 0;
	let mut contributors = Vec::new();

	for (idx, msg) in messages.iter().enumerate() {
		let mut msg_chars = 0;
		let role;
		let mut tombstoned = false;
		let mut folded = false;
		let mut preview_text = String::new();

		match msg {
			Message::User { content } => {
				let has_tool_res = content
					.iter()
					.any(|c| matches!(c, UserContent::ToolResult(_)));
				role = if has_tool_res { "tool_res" } else { "user" };

				for item in content {
					match item {
						UserContent::Text(t) => {
							msg_chars += t.text.len();
							if is_tombstone_text(&t.text) {
								tombstoned = true;
							}
							if is_folded_text(&t.text) {
								folded = true;
							}
							if preview_text.is_empty() {
								preview_text =
									t.text.lines().next().unwrap_or("").trim().to_string();
							}
						}
						UserContent::ToolResult(tr) => {
							for c in &tr.content {
								if let ToolResultContent::Text(t) = c {
									msg_chars += t.text.len();
									if is_tombstone_text(&t.text) {
										tombstoned = true;
									}
									if is_folded_text(&t.text) {
										folded = true;
									}
									if preview_text.is_empty() {
										let first = t.text.lines().next().unwrap_or("").trim();
										preview_text = format!("{}: {first}", tr.name);
									}
								}
							}
						}
						_ => {}
					}
				}
			}
			Message::Assistant(asst) => {
				role = "assistant";
				for item in &asst.content {
					match item {
						AssistantContent::Text(t) => {
							msg_chars += t.text.len();
							if is_tombstone_text(&t.text) {
								tombstoned = true;
							}
							if is_folded_text(&t.text) {
								folded = true;
							}
							if preview_text.is_empty() {
								preview_text =
									t.text.lines().next().unwrap_or("").trim().to_string();
							}
						}
						AssistantContent::ToolCall(tc) => {
							msg_chars += tc.function.name.len();
							if preview_text.is_empty() {
								preview_text = format!("call: {}", tc.function.name);
							}
						}
						_ => {}
					}
				}
			}
			Message::System { content } => {
				role = "system";
				msg_chars += content.len();
				if preview_text.is_empty() {
					preview_text = content.lines().next().unwrap_or("").trim().to_string();
				}
			}
		}

		if tombstoned {
			tombstoned_count += 1;
		}
		if folded {
			folded_count += 1;
		}

		let msg_tokens = msg_chars / 4;
		if preview_text.len() > 60 {
			preview_text.truncate(57);
			preview_text.push_str("...");
		}

		contributors.push(HistoryContributor {
			index: idx,
			role,
			chars: msg_chars,
			tokens: msg_tokens,
			preview: preview_text,
			is_tombstoned: tombstoned,
			is_folded: folded,
		});
	}

	contributors.sort_by_key(|a| std::cmp::Reverse(a.tokens));
	let largest_contributors = contributors.into_iter().take(5).collect();

	let total_estimated_chars =
		system_prompt.chars + tools.total_schema_bytes + history.total_chars;
	let total_estimated_tokens =
		system_prompt.tokens + tools.total_schema_tokens + history.total_tokens;

	ContextAccountingEstimate {
		system_prompt,
		tools,
		history,
		tombstoned_count,
		folded_count,
		largest_contributors,
		total_estimated_tokens,
		total_estimated_chars,
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use rig::message::{Message, ToolResult, ToolResultContent, UserContent};

	#[test]
	fn context_accounting_totals_and_contributors() {
		let messages = vec![
			Message::user(
				"Please analyze this codebase and explain the context architecture.",
			),
			Message::assistant("Here is the plan:\n[code block folded (50 lines)]\nDone."),
			Message::User {
				content: vec![UserContent::ToolResult(ToolResult {
					call: rig::message::ProviderCallId::new("c1").unwrap().into(),
					name: rig::message::ToolName::new("read_file").unwrap(),
					content: vec![ToolResultContent::text(
						"[Output of 'read_file' error for 'foo.rs' (20L, 500 chars) pruned from history — error resolved by subsequent successful edit]",
					)],
					is_error: false,
				})],
			},
		];

		let active_tools = vec!["read_file".to_string(), "grep".to_string()];
		let estimate =
			estimate_context_accounting(&messages, Some(&active_tools), &ModelSpec::Kimi);

		assert_eq!(estimate.tools.total_active_count, 2);
		assert!(estimate.tools.total_schema_bytes > 0);
		assert!(estimate.tools.total_schema_tokens > 0);

		assert_eq!(estimate.tombstoned_count, 1);
		assert_eq!(estimate.folded_count, 1);
		assert_eq!(estimate.largest_contributors.len(), 3);

		// Assert largest contributor is ordered
		assert!(
			estimate.largest_contributors[0].tokens >= estimate.largest_contributors[1].tokens
		);

		// Grand totals check
		assert_eq!(
			estimate.total_estimated_tokens,
			estimate.system_prompt.tokens
				+ estimate.tools.total_schema_tokens
				+ estimate.history.total_tokens
		);
		assert_eq!(
			estimate.total_estimated_chars,
			estimate.system_prompt.chars
				+ estimate.tools.total_schema_bytes
				+ estimate.history.total_chars
		);
	}

	#[test]
	fn effective_active_tools_captured_from_budget() {
		let budget = active_budget();
		budget.set_effective_active_tools(vec!["read_file".into()]);

		let estimate = estimate_context_accounting(&[], None, &ModelSpec::Kimi);
		assert_eq!(estimate.tools.total_active_count, 1);
		assert_eq!(estimate.tools.native_active_count, 1);

		// Soft landing simulation (empty active tools)
		budget.set_effective_active_tools(vec![]);
		let estimate_soft = estimate_context_accounting(&[], None, &ModelSpec::Kimi);
		assert_eq!(estimate_soft.tools.total_active_count, 0);
		assert_eq!(estimate_soft.tools.total_schema_bytes, 0);
		assert_eq!(estimate_soft.tools.total_schema_tokens, 0);
	}
}
