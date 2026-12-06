//! `/watch`: the watches, and a run of what is due.

use ratatui::{
	style::Style,
	text::{Line, Span},
};

use crate::{
	Result,
	loop_v1::{
		memory::{Opened, open, take_notice},
		tools::watch::{list_text, run_due_text, run_named_text, unix_now},
		tui::{
			InlineTui,
			theme::{ACCENT_ERR, ACCENT_WARN, TEXT_BODY, TEXT_MUTED},
		},
	},
};

/// `/watch` lists the watches and when each is next due. `/watch run [name]` runs what is
/// named, or every watch that is due, and shows what is new.
pub(super) async fn handle_watch_command(tui: &mut InlineTui, arg: &str) -> Result<()> {
	let store = match open().await {
		Opened::Ready(store) => store,
		Opened::Off(reason) => {
			let _ = take_notice();
			return off(tui, &reason);
		}
	};
	let arg = arg.trim();
	if let Some(name) = arg.strip_prefix("run") {
		let text = match name.trim() {
			"" => run_due_text(&store).await,
			name => run_named_text(&store, name)
				.await
				.unwrap_or_else(|error| error.to_string()),
		};
		return tui.commit_system_note("watch", card_lines(&text));
	}
	if !arg.is_empty() {
		return tui
			.commit_error("`/watch` lists the watches, or `run [name]` runs what is due");
	}
	match list_text(&store, unix_now()).await {
		Ok(text) => tui.commit_system_note("watch", card_lines(&text)),
		Err(error) => tui.commit_error(&error.to_string()),
	}
}

/// What a run or a list said, as a card: its `watch:` line dimmed, a silent source in the warn
/// colour, the rest as it came.
fn card_lines(text: &str) -> Vec<Line<'static>> {
	text.lines()
		.map(|line| {
			let color = if line.starts_with("watch:") {
				TEXT_MUTED
			} else if line.contains("stayed silent") {
				ACCENT_WARN
			} else {
				TEXT_BODY
			};
			Line::from(Span::styled(line.to_string(), Style::default().fg(color)))
		})
		.collect()
}

/// The file is off for this run, and this is why.
fn off(tui: &mut InlineTui, reason: &str) -> Result<()> {
	tui.commit_system_note(
		"watch",
		vec![Line::from(Span::styled(
			reason.to_string(),
			Style::default().fg(ACCENT_ERR),
		))],
	)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_card_dims_its_head_and_colours_its_silent_sources() {
		let lines = card_lines(
			"watch: 2 watch(es) due · asked 2026-12-06T02:03:00Z\ncoastguard · feed · 2 new of \
			 2 in the feed · asked 2026-12-06T02:03:00Z\nslow stayed silent: a.test answered \
			 429",
		);
		assert_eq!(lines.len(), 3);
		assert_eq!(lines[0].spans[0].style.fg, Some(TEXT_MUTED));
		assert_eq!(lines[1].spans[0].style.fg, Some(TEXT_BODY));
		assert_eq!(lines[2].spans[0].style.fg, Some(ACCENT_WARN));
		assert!(lines[2].spans[0].content.contains("slow stayed silent"));
	}
}
