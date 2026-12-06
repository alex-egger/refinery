//! `/dossier export`: the dossier, or one entity's neighbourhood, written out as
//! Markdown with a Mermaid graph, every row citing its kept source.

use ratatui::{
	style::Style,
	text::{Line, Span},
};

use super::help;

use crate::{
	AnyError, Result,
	loop_v1::{
		memory::{Neighbour, RelationLine, counted, resolve_entity},
		tools::workspace::resolve_workspace_path,
		tui::{InlineTui, theme::TEXT_MUTED},
	},
};

/// `/dossier export <file>.md [<name>]`.
pub(super) async fn export(
	tui: &mut InlineTui,
	store: &std::sync::Arc<crate::loop_v1::memory::Store>,
	rest: &str,
) -> Result<()> {
	let mut parts = rest.splitn(2, char::is_whitespace);
	let file = parts.next().unwrap_or("").trim();
	let name = parts.next().unwrap_or("").trim();
	if file.is_empty() {
		return tui.commit_error(
			"`/dossier export <file>.md [<name>]` takes a Markdown file of the workspace, and \
			 optionally a name to export the neighbourhood of",
		);
	}
	if !file.ends_with(".md") {
		return tui
			.commit_error("the export is written as Markdown: name the file <something>.md");
	}
	let (title, entities, relations, sources) = if name.is_empty() {
		let (entities, relations) = store.dossier_all().await.map_err(|error| {
			AnyError::from(format!("the dossier could not be read: {error}"))
		})?;
		let sources = source_lines(store, &entities, &relations).await;
		("the dossier".to_string(), entities, relations, sources)
	} else {
		// A name the user gave that resolves to nothing is a card, not a crash: an `Err` out of
		// a slash command is fatal to the terminal.
		let start = match resolve_entity(store, name, "dossier_add").await {
			Ok(start) => start,
			Err(error) => return tui.commit_error(&error.to_string()),
		};
		let hood = store
			.dossier_neighbourhood(start, 1)
			.await
			.map_err(|error| {
				AnyError::from(format!("the neighbourhood could not be walked: {error}"))
			})?;
		let mut entities = vec![hood.start.clone()];
		entities.extend(hood.others.iter().cloned());
		let sources = source_lines(store, &entities, &hood.relations).await;
		(
			hood.start.entity.name.clone(),
			entities,
			hood.relations,
			sources,
		)
	};
	if entities.is_empty() {
		return tui.commit_error("nothing is kept in the dossier yet: an entity is added from a stored source, with dossier_add");
	}
	let markdown = export_markdown(&title, &entities, &relations, &sources);
	// A file the user named that cannot be resolved or written is a card, not a crash: an `Err`
	// out of a slash command is fatal to the terminal.
	let path = match resolve_workspace_path(file) {
		Ok(path) => path,
		Err(error) => {
			return tui.commit_error(&format!(
				"'{file}' is not a file this workspace holds ({error})"
			));
		}
	};
	if let Err(error) = std::fs::write(&path, &markdown) {
		return tui.commit_error(&format!("cannot write '{file}': {error}"));
	}
	tui.commit_system_note(
		&format!("dossier export · {file}"),
		vec![
			Line::from(Span::styled(
				format!(
					"{} written · {} · {} · the citations are the stored sources, checkable with /sources check",
					path.display(),
					counted(entities.len() as i64, "entity"),
					counted(relations.len() as i64, "relation"),
				),
				Style::default().fg(TEXT_MUTED),
			)),
			help(
				"every entity and every relation in the file cites its source; a missing link means none was kept",
			),
		],
	)
}

/// The full line of every source the entities and relations cite.
async fn source_lines(
	store: &std::sync::Arc<crate::loop_v1::memory::Store>,
	entities: &[Neighbour],
	relations: &[RelationLine],
) -> Vec<String> {
	let mut ids: Vec<i64> = entities.iter().map(|kept| kept.entity.source_id).collect();
	ids.extend(relations.iter().map(|line| line.relation.source_id));
	ids.sort_unstable();
	ids.dedup();
	let mut lines = Vec::new();
	for id in ids {
		if let Ok(Some(stored)) = store.by_id(id).await {
			lines.push(stored.source.line());
		}
	}
	lines
}

// ---------------------------------------------------------------------------------------
// The Markdown export
// ---------------------------------------------------------------------------------------

/// A cell of a Markdown table, with its pipes and its own pipes calmed.
fn cell(text: &str) -> String {
	text.replace('|', "\\|").replace('\n', " ")
}

/// The dossier as Markdown: the entities, the relations with their citations, and a Mermaid
/// graph. Every row carries its source, because the file is only what the kept sources say.
pub(super) fn export_markdown(
	title: &str,
	entities: &[Neighbour],
	relations: &[RelationLine],
	sources: &[String],
) -> String {
	let mut out = format!("# Dossier: {title}\n\n");
	out.push_str(
		"What follows is what the kept sources say. A missing link means none was kept, and \
		 nothing here names a suspect.\n\n",
	);
	out.push_str("## Entities\n\n");
	out.push_str("| # | kind | name | also known as | noted | source |\n");
	out.push_str("|---|------|------|---------------|-------|--------|\n");
	for entity in entities {
		out.push_str(&format!(
			"| {} | {} | {} | {} | {} | [S{}] |\n",
			entity.entity.id,
			cell(&entity.entity.kind),
			cell(&entity.entity.name),
			cell(&entity.aliases.join(", ")),
			cell(&entity.entity.note),
			entity.entity.source_id,
		));
	}
	out.push_str("\n## Relations\n\n");
	out.push_str("| from | verb | to | dated | noted | source |\n");
	out.push_str("|------|------|----|-------|-------|--------|\n");
	for line in relations {
		let dated = line.date();
		out.push_str(&format!(
			"| #{} {} | {} | #{} {} | {} | {} | [S{}] |\n",
			line.relation.from_id,
			cell(&line.from_name),
			cell(&line.relation.verb),
			line.relation.to_id,
			cell(&line.to_name),
			if dated.is_empty() { "not dated" } else { dated },
			cell(&line.relation.note),
			line.relation.source_id,
		));
	}
	if relations.is_empty() {
		out.push_str("\nNo relation is kept: a missing link means none was kept.\n");
	}
	out.push_str("\n## Graph\n\n```mermaid\ngraph TD\n");
	for entity in entities {
		out.push_str(&format!(
			"  e{}[\"{} {}\"]\n",
			entity.entity.id,
			entity.entity.id,
			mermaid(&format!("{} {}", entity.entity.name, entity.entity.kind)),
		));
	}
	for line in relations {
		let dated = line.date();
		out.push_str(&format!(
			"  e{} -->|\"{} {}\"| e{}\n",
			line.relation.from_id,
			mermaid(&line.relation.verb),
			if dated.is_empty() {
				"not dated".to_string()
			} else {
				format!("{} S{}", dated, line.relation.source_id)
			},
			line.relation.to_id,
		));
	}
	out.push_str("```\n");
	if !sources.is_empty() {
		out.push_str("\n## Sources\n\n");
		for source in sources {
			out.push_str(&format!("- {source}\n"));
		}
	}
	out
}

/// Text as a Mermaid label takes it: the marks that end a string are calmed.
fn mermaid(text: &str) -> String {
	text.replace(['"', '\\', '[', ']', '(', ')'], " ")
		.split_whitespace()
		.collect::<Vec<_>>()
		.join(" ")
}
