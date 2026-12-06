//! `/dossier remove`: an entity removed, and only with the number of the source it was
//! added from in hand.

use ratatui::{
	style::Style,
	text::{Line, Span},
};

use crate::{
	AnyError, Result,
	loop_v1::{
		memory::{cited_number, resolve_entity},
		tui::{InlineTui, theme::TEXT_DIM, theme::TEXT_MUTED},
	},
};

/// `/dossier remove <name> <[S#]>`.
pub(super) async fn remove(
	tui: &mut InlineTui,
	store: &std::sync::Arc<crate::loop_v1::memory::Store>,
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
	let start = resolve_entity(store, &word, "dossier_add")
		.await
		.map_err(|error| AnyError::from(error.to_string()))?;
	let said = store
		.dossier_remove_checked(start.entity.id, number)
		.await
		.map_err(AnyError::from)?;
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
