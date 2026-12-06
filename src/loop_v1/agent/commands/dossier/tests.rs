//! Tests for the drawing and the Markdown export.

use super::draw::drawing;
use super::export::export_markdown;
use crate::loop_v1::memory::{
	DossierEntity, DossierRelation, Neighbour, Neighbourhood, RelationLine,
};

/// An entity to build a neighbourhood of.
fn entity(id: i64, kind: &str, name: &str) -> Neighbour {
	Neighbour {
		entity: DossierEntity {
			id,
			kind: kind.to_string(),
			name: name.to_string(),
			note: String::new(),
			source_id: 5,
			added_at: "2026-12-06T02:03:00Z".to_string(),
		},
		aliases: Vec::new(),
	}
}

/// A relation between two entities, dated or not.
fn relation(
	id: i64,
	from: i64,
	to: i64,
	verb: &str,
	as_of: &str,
	kept_on: &str,
) -> RelationLine {
	RelationLine {
		relation: DossierRelation {
			id,
			from_id: from,
			to_id: to,
			verb: verb.to_string(),
			source_id: 7,
			as_of: as_of.to_string(),
			note: String::new(),
			recorded_at: "2026-12-06T02:03:00Z".to_string(),
		},
		from_name: String::new(),
		from_kind: String::new(),
		to_name: String::new(),
		to_kind: String::new(),
		kept_on: kept_on.to_string(),
	}
}

fn hood(
	start: Neighbour,
	others: Vec<Neighbour>,
	relations: Vec<RelationLine>,
) -> Neighbourhood {
	Neighbourhood {
		start,
		others,
		relations,
		depth_asked: 1,
		depth_reached: 1,
	}
}

#[test]
fn the_drawing_puts_the_entity_in_the_middle_and_the_relations_around_it() {
	let mut ada = entity(12, "person", "Ada Kernel");
	ada.aliases = vec!["A. Kernel".to_string()];
	let mut from = relation(1, 9, 12, "met", "2024-03-15", "2026-12-01");
	from.from_name = "Bob Cipher".to_string();
	from.from_kind = "person".to_string();
	from.to_name = "Ada Kernel".to_string();
	from.to_kind = "person".to_string();
	let mut to = relation(2, 12, 13, "owns", "", "2026-12-01");
	to.from_name = "Ada Kernel".to_string();
	to.from_kind = "person".to_string();
	to.to_name = "Kernel Systems".to_string();
	to.to_kind = "organisation".to_string();
	let drawn = drawing(&hood(
		ada,
		vec![entity(13, "organisation", "Kernel Systems")],
		vec![from, to],
	));
	let rows: Vec<&str> = drawn.lines().collect();
	// With one relation on each side, every box hangs on the same rows, so the row that
	// carries the entity carries its neighbours too.
	let middle = rows
		.iter()
		.find(|row| row.contains("#12 person Ada Kernel"));
	let middle = middle.unwrap_or_else(|| panic!("{rows:?}"));
	assert!(middle.contains("#9 person Bob Cipher"), "{middle}");
	assert!(
		middle.contains("#13 organisation Kernel Systems"),
		"{middle}"
	);
	// The entity's aliases sit under its name, and its citation under those.
	let alias_row = rows
		.iter()
		.find(|row| row.contains("also: A. Kernel"))
		.unwrap_or_else(|| panic!("{rows:?}"));
	assert!(alias_row.contains("A. Kernel"), "{alias_row}");
	assert!(rows.iter().any(|row| row.contains("from [S5]")));
	// The relations carry their verb, their date and their citation.
	assert!(
		rows.iter()
			.any(|row| row.contains("met · 2024-03-15 · [S7]"))
	);
	assert!(
		rows.iter()
			.any(|row| row.contains("owns · 2026-12-01 · [S7]"))
	);
	// The connectors run from the middle box to both sides: a row that carries both a run of
	// dashes and a wall is a connector meeting its box.
	let connector = rows
		.iter()
		.find(|row| row.contains("--") && row.contains('|'))
		.unwrap_or_else(|| panic!("{rows:?}"));
	assert!(connector.contains('|'), "{connector}");
}

#[test]
fn a_neighbourhood_without_relations_draws_the_entity_and_says_so() {
	let drawn = drawing(&hood(entity(12, "person", "Ada Kernel"), vec![], vec![]));
	assert!(drawn.contains("#12 person Ada Kernel"), "{drawn}");
	assert!(drawn.contains("from [S5]"), "{drawn}");
	// One box, and nothing hanging off it: four corners, four rows.
	assert_eq!(drawn.matches('+').count(), 4, "{drawn}");
	assert_eq!(drawn.lines().count(), 4, "{drawn}");
}

#[test]
fn the_export_carries_the_tables_the_graph_and_the_sources() {
	let mut ada = entity(12, "person", "Ada Kernel");
	ada.aliases = vec!["A. Kernel".to_string()];
	ada.entity.note = "named in the filing".to_string();
	let mut line = relation(1, 12, 13, "owns", "2019-06-01", "2026-12-01");
	line.from_name = "Ada Kernel".to_string();
	line.to_name = "Kernel Systems".to_string();
	let sources = vec![
		"[S5] A filing · https://a.test/filing · web · fetched 2026-12-01".to_string(),
		"[S7] A report · https://a.test/report · web · fetched 2026-12-01".to_string(),
	];
	let markdown = export_markdown(
		"Ada Kernel",
		&[ada, entity(13, "organisation", "Kernel Systems")],
		&[line.clone()],
		&sources,
	);
	assert!(
		markdown.starts_with("# Dossier: Ada Kernel\n\n"),
		"{markdown}"
	);
	assert!(
		markdown
			.contains("A missing link means none was kept, and nothing here names a suspect."),
		"{markdown}"
	);
	assert!(
		markdown
			.contains("| 12 | person | Ada Kernel | A. Kernel | named in the filing | [S5] |")
	);
	assert!(
		markdown
			.contains("| #12 Ada Kernel | owns | #13 Kernel Systems | 2019-06-01 |  | [S7] |")
	);
	assert!(markdown.contains("```mermaid\ngraph TD\n  e12[\"12 Ada Kernel person\"]\n"));
	assert!(markdown.contains("-->|\"owns 2019-06-01 S7\"|"));
	assert!(markdown.contains("- [S5] A filing · https://a.test/filing"));
	// A relation no source dates says so rather than carrying a wrong day.
	let mut undated = relation(1, 12, 13, "owns", "", "");
	undated.from_name = "Ada Kernel".to_string();
	undated.to_name = "Kernel Systems".to_string();
	let markdown = export_markdown(
		"Ada Kernel",
		&[entity(12, "person", "Ada Kernel")],
		&[undated],
		&sources,
	);
	assert!(markdown.contains("| not dated |"), "{markdown}");
	assert!(markdown.contains("-->|\"owns not dated\"|"), "{markdown}");
}
