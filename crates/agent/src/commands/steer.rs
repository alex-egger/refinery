//! `/steer`: a directive that takes priority over the active or next turn.

use ratatui::text::Line;

use super::{CommandCtx, SlashOutcome};
use refinery_base::Result;
use refinery_tui::cards::{accent_bold, bright, dim, muted, ok};

pub(super) fn handle_steer_command(
	ctx: &mut CommandCtx<'_>,
	arg: &str,
) -> Result<SlashOutcome> {
	if arg.is_empty() {
		ctx.tui.commit_system_note(
			"steering usage",
			vec![
				Line::from(vec![muted("usage: "), accent_bold("/steer <instructions>")]),
				Line::from(dim(
					"injects high-priority steering instructions into the active or next turn",
				)),
			],
		)?;
		return Ok(SlashOutcome::Continue);
	}
	ctx.tui.commit_system_note(
		"steering directive injected",
		vec![
			Line::from(vec![accent_bold("Directive: "), bright(arg.to_string())]),
			Line::from(ok(
				"This directive takes immediate priority for orchestrator planning and delegation.",
			)),
		],
	)?;
	Ok(SlashOutcome::Steer(arg.to_string()))
}
