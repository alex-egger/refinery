//! `/tools`: the MCP servers behind the run and every tool name registered on them.

use ratatui::text::Line;

use super::{CommandCtx, SlashOutcome};
use refinery_base::Result;
use refinery_tui::cards::{accent, body, dim, ok};

pub(super) fn handle_tools_command(ctx: &mut CommandCtx<'_>) -> Result<SlashOutcome> {
	let mcp_label = if ctx.mcp_connected.is_empty() {
		"none".to_string()
	} else {
		ctx.mcp_connected
			.iter()
			.map(|(n, count)| format!("{n} ({count})"))
			.collect::<Vec<_>>()
			.join(" · ")
	};
	let mut lines = vec![Line::from(vec![dim("mcp servers: "), ok(mcp_label)])];
	for name in ctx.tool_names {
		lines.push(Line::from(vec![accent("• "), body(name.clone())]));
	}
	let title = format!("registered tools ({})", ctx.tool_names.len());
	ctx.tui.commit_system_note(&title, lines)?;
	Ok(SlashOutcome::Continue)
}
