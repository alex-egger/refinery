//! Help text for `/help` and its aliases.
//!
//! The command rows are read from [`crate::loop_v1::command_table`], so a command that works is
//! a command this lists. Only the rows that are not commands — the composer's own keys — are
//! written here.

use ratatui::{
	style::Style,
	text::{Line, Span},
};

use crate::{
	Result,
	loop_v1::{
		command_table::COMMANDS,
		tui::{
			InlineTui,
			theme::{ACCENT_WARN, BRAND_CYAN, BRAND_VIOLET, TEXT_BODY, TEXT_MUTED},
		},
	},
};

/// One row: what to type in the accent, what it does in the body colour.
fn row(head: &str, tail: &str) -> Line<'static> {
	Line::from(vec![
		Span::styled(format!("{head:<26}"), Style::default().fg(BRAND_CYAN)),
		Span::styled(format!(" — {tail}"), Style::default().fg(TEXT_BODY)),
	])
}

/// A row that is not a command: the composer's own keys.
fn key_row(head: &str, tail: &str, colour: ratatui::style::Color) -> Line<'static> {
	Line::from(vec![
		Span::styled(format!("{head:<26}"), Style::default().fg(colour)),
		Span::styled(tail.to_string(), Style::default().fg(TEXT_MUTED)),
	])
}

pub(super) fn commit_help(tui: &mut InlineTui) -> Result<()> {
	let mut lines: Vec<Line<'static>> = COMMANDS
		.iter()
		.map(|spec| {
			let mut head = spec.label();
			if !spec.aliases.is_empty() {
				head.push_str(&format!(" · {}", spec.aliases.join(" · ")));
			}
			if !spec.ex.is_empty() {
				head.push_str(&format!(" · :{}", spec.ex[0]));
			}
			row(&head, spec.summary)
		})
		.collect();
	lines.push(row(
		"@file · $ command",
		"bring a file along with @, from a list; run a command of your own with $",
	));
	lines.push(row(
		"y · a · n · esc",
		"while a tool call waits: allow once, always for that tool, or refuse it",
	));
	lines.push(key_row(
		"vim normal (Esc):",
		"hjkl · w/b/e · 0/^/$ · gg/G · % · f/F/t/T · i/I/a/A/o/O · dd/cw/D/C/x/r/~/J · yy/p/P · u/Ctrl+R",
		ACCENT_WARN,
	));
	lines.push(key_row(
		"insert & ex (:):",
		"Enter send · Alt+Enter/Ctrl+J nl · Ctrl+P/N or ↑/↓ hist · :w send · :d clear draft · Ctrl+C cancel",
		BRAND_VIOLET,
	));
	tui.commit_system_note("commands & vim ergonomics", lines)?;
	Ok(())
}
