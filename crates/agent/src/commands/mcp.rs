//! `/mcp`: what is connected, and turning servers on or off.

use ratatui::text::Line;

use super::{CommandCtx, SlashOutcome};
use refinery_base::Result;

pub(super) fn handle_mcp_command(ctx: &mut CommandCtx<'_>, arg: &str) -> Result<SlashOutcome> {
	let mut parts = arg.splitn(2, char::is_whitespace);
	let action = parts.next().unwrap_or("");
	let target = parts.next().map(str::trim).filter(|s| !s.is_empty());
	match action {
		"" | "status" => {
			let connected = if ctx.mcp_connected.is_empty() {
				"none".to_string()
			} else {
				ctx.mcp_connected
					.iter()
					.map(|(name, count)| format!("{name} ({count} tools)"))
					.collect::<Vec<_>>()
					.join(" · ")
			};
			let mut lines = vec![Line::from(format!("on: {connected}"))];
			if !ctx.mcp_stopped.is_empty() {
				lines.push(Line::from(format!("off: {}", ctx.mcp_stopped.join(", "))));
			}
			lines.push(Line::from(
				"turn on: /mcp on [server|*] · turn off: /mcp off [server|*] · allow a held one: /mcp allow [server|*]",
			));
			ctx.tui.commit_system_note("mcp status", lines)?;
		}
		"on" | "discover" => {
			return Ok(SlashOutcome::DiscoverMcp(target.unwrap_or("*").to_string()));
		}
		"off" | "stop" => {
			return Ok(SlashOutcome::OffMcp(target.unwrap_or("*").to_string()));
		}
		"allow" => {
			return Ok(SlashOutcome::AllowMcp(target.unwrap_or("*").to_string()));
		}
		_ => {
			ctx.tui.commit_error(
				"usage: /mcp [status] | /mcp on [server|*] | /mcp off [server|*] | /mcp allow [server|*]",
			)?;
		}
	}
	Ok(SlashOutcome::Continue)
}
