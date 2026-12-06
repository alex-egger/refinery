//! `/dossier`: the neighbourhood of an entity, drawn in box characters, the dossier
//! written out as Markdown, and an entity removed with its source's number in hand.
//!
//! The handler is here; the drawing, the export and the removal are one part each under
//! `draw`, `export` and `remove`, with the tests in `tests`.

mod draw;
mod export;
mod remove;

#[cfg(test)]
mod tests;

use ratatui::{
	style::Style,
	text::{Line, Span},
};

use crate::{
	Result,
	loop_v1::{
		memory::{Opened, open, take_notice},
		tui::{InlineTui, theme::TEXT_MUTED},
	},
};

use draw::draw;
use export::export;
use remove::remove;

/// `/dossier <name>` draws the neighbourhood of the entity the name names. `/dossier export
/// <file>.md [<name>]` writes a Markdown file: the entities, the relations with their citations
/// and a Mermaid graph. `/dossier remove <name> <[S#]>` removes an entity, only with the number
/// of the source it was added from.
pub(super) async fn handle_dossier_command(tui: &mut InlineTui, arg: &str) -> Result<()> {
	let store = match open().await {
		Opened::Ready(store) => store,
		Opened::Off(reason) => {
			let _ = take_notice();
			return off(tui, &reason);
		}
	};
	let arg = arg.trim();
	if arg.is_empty() {
		return tui.commit_system_note(
			"dossier",
			vec![
				help("`/dossier <name>` draws the neighbourhood of an entity"),
				help("`/dossier export <file>.md [<name>]` writes the entities, the relations with their citations and a Mermaid graph"),
				help("`/dossier remove <name> <[S#]>` removes an entity, only with the number of the source it was added from"),
			],
		);
	}
	if let Some(rest) = arg.strip_prefix("export") {
		return export(tui, &store, rest.trim()).await;
	}
	if let Some(rest) = arg.strip_prefix("remove") {
		return remove(tui, &store, rest.trim()).await;
	}
	draw(tui, &store, arg).await
}

/// One command word as the usage note shows it.
fn help(text: &str) -> Line<'static> {
	Line::from(Span::styled(
		text.to_string(),
		Style::default().fg(TEXT_MUTED),
	))
}

/// The file is off for this run, and this is why.
fn off(tui: &mut InlineTui, reason: &str) -> Result<()> {
	tui.commit_system_note(
		"dossier",
		vec![Line::from(Span::styled(
			reason.to_string(),
			Style::default().fg(TEXT_MUTED),
		))],
	)
}
