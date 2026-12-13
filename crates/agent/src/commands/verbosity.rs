//! `/verbosity`: cycle or set how much of a turn the terminal shows.

use ratatui::text::Line;

use super::{CommandCtx, SlashOutcome};
use refinery_base::Result;
use refinery_tui::Verbosity;
use refinery_tui::cards::{accent_bold, body};

pub(super) fn handle_verbosity_command(
	ctx: &mut CommandCtx<'_>,
	arg: &str,
) -> Result<SlashOutcome> {
	let next = if arg.is_empty() {
		ctx.verbosity.cycle()
	} else if let Some(v) = Verbosity::from_arg(arg) {
		v
	} else {
		ctx.tui.commit_error(&format!(
			"unknown verbosity '{arg}' (expected: verbose, full, or compact)"
		))?;
		return Ok(SlashOutcome::Continue);
	};
	*ctx.verbosity = next;
	let label = ctx.verbosity.label();
	ctx.tui.commit_system_note(
		"verbosity updated",
		vec![Line::from(vec![body("mode set to "), accent_bold(label)])],
	)?;
	Ok(SlashOutcome::Continue)
}
