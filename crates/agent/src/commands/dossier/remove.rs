//! `/dossier remove`: an entity removed, and only with the number of the source it was
//! added from in hand.

use ratatui::{
	style::Style,
	text::{Line, Span},
};

use refinery_base::Result;
use refinery_memory::{cited_number, resolve_entity};
use refinery_tui::{
	FrontEnd,
	theme::{TEXT_DIM, TEXT_MUTED},
};

/// `/dossier remove <name> <[S#]>`.
pub(super) async fn remove(
	tui: &mut dyn FrontEnd,
	store: &std::sync::Arc<refinery_memory::Store>,
	rest: &str,
) -> Result<()> {
	let words: Vec<&str> = rest.split_whitespace().collect();
	if words.len() < 2 {
		return tui.commit_error(
			"`/dossier remove <name> <[S#]>` takes the name, and the number of the source the \
			 entity was added from, in hand",
		);
	}
	let cited = words[words.len() - 1];
	let word = words[..words.len() - 1].join(" ");
	let Some(number) = cited_number(cited) else {
		return tui.commit_error(&format!(
			"the source is a citation of a stored source, as [S12], not {cited:?}"
		));
	};
	// A name the user gave that resolves to nothing, and a source's number that is not the one
	// the entity was added from, are cards, not crashes: an `Err` out of a slash command is
	// fatal to the terminal.
	let start = match resolve_entity(store, &word, "dossier_add").await {
		Ok(start) => start,
		Err(error) => return tui.commit_error(&error.to_string()),
	};
	let said = match store.dossier_remove_checked(start.entity.id, number).await {
		Ok(said) => said,
		Err(sentence) => return tui.commit_error(&sentence.to_string()),
	};
	let mut lines = Vec::new();
	for (at, row) in said.lines().enumerate() {
		let color = if at == 0 { TEXT_MUTED } else { TEXT_DIM };
		lines.push(Line::from(Span::styled(
			row.to_string(),
			Style::default().fg(color),
		)));
	}
	tui.commit_system_note("dossier remove", lines)
}
