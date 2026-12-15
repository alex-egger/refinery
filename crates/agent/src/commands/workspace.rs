//! `/clear`, `/diff` and `/verify`: conversation reset, workspace diff, and the cargo gate.

use ratatui::{
	style::Style,
	text::{Line, Span},
};

use super::{CommandCtx, SlashOutcome};
use refinery_base::Result;
use refinery_tui::cards::{body, dim};
use refinery_tui::theme::{ACCENT_OK, ACCENT_WARN, FLAME, TEXT_MUTED};

/// `/clear`: drop the conversation, leaving the workspace as it is.
pub(super) fn handle_clear_command(ctx: &mut CommandCtx<'_>) -> Result<SlashOutcome> {
	let count = ctx.messages.len();
	ctx.messages.clear();
	// What was saved of the tab stays in the file; what is saved next is a new conversation.
	ctx.conversation.start_over();
	ctx.tui.commit_system_note(
		"history cleared",
		vec![Line::from(body(format!("cleared {count} messages")))],
	)?;
	Ok(SlashOutcome::Continue)
}

/// `/diff`: the workspace against a target, optionally as a stat.
pub(super) async fn handle_diff_command(
	ctx: &mut CommandCtx<'_>,
	arg: &str,
) -> Result<SlashOutcome> {
	let stat = arg.contains("stat");
	let target = if arg.is_empty() || arg == "stat" {
		None
	} else {
		Some(arg.replace("stat", "").trim().to_string())
	};
	let diff_args = refinery_tools::diff::WorkspaceDiffArgs {
		path: None,
		stat: Some(stat),
		context: None,
		target,
	};
	match refinery_tools::diff::workspace_diff_exec(diff_args).await {
		Ok(out) => {
			let lines: Vec<Line> = out
				.lines()
				.map(|l| {
					let style = if l.starts_with('+') && !l.starts_with("+++") {
						Style::default().fg(ACCENT_OK)
					} else if l.starts_with('-') && !l.starts_with("---") {
						Style::default().fg(ACCENT_WARN)
					} else if l.starts_with("@@") {
						Style::default().fg(FLAME)
					} else {
						Style::default().fg(TEXT_MUTED)
					};
					Line::from(Span::styled(l.to_string(), style))
				})
				.collect();
			ctx.tui.commit_system_note("workspace diff", lines)?;
		}
		Err(e) => ctx.tui.commit_error(&format!("diff failed: {e}"))?,
	}
	Ok(SlashOutcome::Continue)
}

/// `/verify`: run the cargo gate in the workspace and show what it said.
pub(super) async fn handle_verify_command(
	ctx: &mut CommandCtx<'_>,
	arg: &str,
) -> Result<SlashOutcome> {
	let use_clippy = arg.contains("clippy");
	let filter = if arg.is_empty() || arg == "clippy" {
		None
	} else {
		Some(arg.replace("clippy", "").trim().to_string())
	};
	ctx.tui.commit_system_note(
		"running cargo verify...",
		vec![Line::from(dim("executing cargo fmt + check + test..."))],
	)?;
	match refinery_tools::cargo::cargo_verify(Some(true), Some(use_clippy), filter).await {
		Ok(out) => {
			let is_ok = out.contains("[workspace verified ✓]");
			let style = if is_ok {
				Style::default().fg(ACCENT_OK)
			} else {
				Style::default().fg(ACCENT_WARN)
			};
			let lines: Vec<Line> = out
				.lines()
				.map(|l| Line::from(Span::styled(l.to_string(), style)))
				.collect();
			ctx.tui.commit_system_note("verification result", lines)?;
		}
		Err(e) => ctx.tui.commit_error(&format!("verification failed: {e}"))?,
	}
	Ok(SlashOutcome::Continue)
}
