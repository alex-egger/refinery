//! `/build` and `/design`: the mode a tab answers in.
//!
//! The command says what the mode asks for and hands the outcome back: the tab's mode changes,
//! and a goal or a question typed with it becomes the next prompt, answered under the new mode.

use ratatui::{
	style::Style,
	text::{Line, Span},
};

use crate::mode::Mode;
use refinery_base::Result;
use refinery_tui::{
	FrontEnd,
	theme::{TEXT_BODY, TEXT_MUTED},
};

use super::parsing::SlashOutcome;

/// `/build [<goal>|off]` and `/design [<question>|off]`: the mode this tab answers in, and
/// the first prompt to answer in it.
pub(super) fn handle_mode_command(
	tui: &mut dyn FrontEnd,
	mode: Mode,
	arg: &str,
) -> Result<SlashOutcome> {
	let arg = arg.trim();
	if arg == "off" {
		tui.commit_system_note(
			&format!("{} mode off", mode.name()),
			vec![Line::from(Span::styled(
				"this tab answers plainly again",
				Style::default().fg(TEXT_MUTED),
			))],
		)?;
		return Ok(SlashOutcome::Mode(None, None));
	}
	tui.commit_system_note(&format!("{} mode", mode.name()), card(mode))?;
	Ok(SlashOutcome::Mode(
		Some(mode),
		(!arg.is_empty()).then(|| arg.to_string()),
	))
}

/// The card that says what the mode asks for, how long it lasts, and how to leave it.
fn card(mode: Mode) -> Vec<Line<'static>> {
	let (what, other) = match mode {
		Mode::Build => (
			"this tab builds: make the change in the workspace, then verify it",
			"/design plans instead",
		),
		Mode::Design => (
			"this tab designs: the steps, the files, the risks and the checks, and no edit",
			"/build builds instead",
		),
	};
	vec![
		Line::from(Span::styled(
			what.to_string(),
			Style::default().fg(TEXT_BODY),
		)),
		Line::from(Span::styled(
			"every prompt in this tab is answered under it",
			Style::default().fg(TEXT_MUTED),
		)),
		Line::from(Span::styled(
			format!("/{} off leaves the mode · {other}", mode.name()),
			Style::default().fg(TEXT_MUTED),
		)),
		Line::from(Span::styled(
			"the model is told what this tab wants; every tool still asks before it runs",
			Style::default().fg(TEXT_MUTED),
		)),
	]
}

#[cfg(test)]
mod tests {
	use super::*;

	/// The card names the mode, says how to leave it, and says that tools still ask.
	#[test]
	fn the_card_says_what_the_mode_asks_and_how_to_leave_it() {
		for (mode, expected) in [
			(Mode::Build, "/build off leaves the mode"),
			(Mode::Design, "/design off leaves the mode"),
		] {
			let lines: Vec<String> = card(mode).iter().map(|line| line.to_string()).collect();
			assert_eq!(lines.len(), 4, "{lines:?}");
			assert!(
				lines.iter().any(|line| line.contains(expected)),
				"{lines:?}"
			);
			assert!(
				lines
					.iter()
					.any(|line| line.contains("asks before it runs")),
				"{lines:?}"
			);
		}
	}
}
