//! `/dossier`: the neighbourhood of an entity, drawn in box characters, the dossier written out
//! as Markdown, and an entity removed with its source's number in hand.

use ratatui::{
	style::Style,
	text::{Line, Span},
};

use crate::{
	AnyError, Result,
	loop_v1::{
		memory::{
			Neighbour, Neighbourhood, Opened, RelationLine, cited_number, counted, open,
			resolve_entity, take_notice,
		},
		tools::workspace::resolve_workspace_path,
		tui::{InlineTui, theme::TEXT_DIM, theme::TEXT_MUTED},
	},
};

/// The most characters of one line inside a box of the drawing.
const LINE_MAX: usize = 44;
/// The space between the columns of the drawing.
const GAP: usize = 3;
/// The lines of a relation box: two borders around its two lines.
const REL_BOX_HEIGHT: usize = 4;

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

/// `/dossier <name>`: the neighbourhood at one link, drawn.
async fn draw(
	tui: &mut InlineTui,
	store: &std::sync::Arc<crate::loop_v1::memory::Store>,
	word: &str,
) -> Result<()> {
	let start = resolve_entity(store, word, "dossier_add")
		.await
		.map_err(|error| AnyError::from(error.to_string()))?;
	let hood = store
		.dossier_neighbourhood(start, 1)
		.await
		.map_err(|error| {
			AnyError::from(format!("the neighbourhood could not be walked: {error}"))
		})?;
	let mut lines = vec![Line::from(Span::styled(
		format!(
			"{} · {} entity(s) within 1 link · {} relation(s) · this is what the kept sources say",
			hood.start.title(),
			hood.others.len(),
			hood.relations.len(),
		),
		Style::default().fg(TEXT_MUTED),
	))];
	for row in drawing(&hood).lines() {
		lines.push(Line::from(row.to_string()));
	}
	if hood.relations.is_empty() {
		lines.push(help(
			"no relation is kept: a missing link means none was kept, and this names no suspect",
		));
	}
	tui.commit_system_note(&format!("dossier · {}", hood.start.entity.name), lines)
}

/// `/dossier export <file>.md [<name>]`.
async fn export(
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
		let start = resolve_entity(store, name, "dossier_add")
			.await
			.map_err(|error| AnyError::from(error.to_string()))?;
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
	let path =
		resolve_workspace_path(file).map_err(|error| AnyError::from(error.to_string()))?;
	std::fs::write(&path, &markdown)
		.map_err(|error| AnyError::from(format!("cannot write '{file}': {error}")))?;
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

/// `/dossier remove <name> <[S#]>`.
async fn remove(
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
// The drawing
// ---------------------------------------------------------------------------------------

/// A box of the drawing: its lines, all padded to the width of the widest.
struct Panel {
	lines: Vec<String>,
	width: usize,
}

impl Panel {
	fn new(lines: Vec<String>) -> Self {
		let width = lines
			.iter()
			.map(|line| line.chars().count())
			.max()
			.unwrap_or(1);
		Self { lines, width }
	}

	/// The box: a top border, its lines, a bottom border.
	fn height(&self) -> usize {
		self.lines.len() + 2
	}
}

/// One line of a box, cut where it would make the column too wide.
fn cut(text: &str, max: usize) -> String {
	let mut cut: String = text.chars().take(max).collect();
	if cut.chars().count() < text.chars().count() {
		if cut.chars().count() > 0 {
			cut.pop();
		}
		cut.push('…');
	}
	cut
}

/// A grid of characters the drawing is stamped onto.
struct Grid {
	rows: Vec<Vec<char>>,
}

impl Grid {
	fn new(rows: usize, cols: usize) -> Self {
		Self {
			rows: vec![vec![' '; cols]; rows],
		}
	}

	fn put(&mut self, row: usize, col: usize, ch: char) {
		if let Some(line) = self.rows.get_mut(row)
			&& let Some(cell) = line.get_mut(col)
		{
			*cell = ch;
		}
	}

	fn box_at(&mut self, top: usize, left: usize, panel: &Panel) {
		let width = panel.width;
		for (at, line) in panel.lines.iter().enumerate() {
			for (offset, ch) in line.chars().enumerate() {
				self.put(top + 1 + at, left + 1 + offset, ch);
			}
			// The sides of the box, one row per line.
			self.put(top + 1 + at, left, '|');
			self.put(top + 1 + at, left + width + 1, '|');
		}
		let border: String = std::iter::repeat_n('-', width).collect();
		self.put_str(top, left + 1, &border);
		self.put_str(top + panel.lines.len() + 1, left + 1, &border);
		for side in [top, top + panel.lines.len() + 1] {
			self.put(side, left, '+');
			self.put(side, left + width + 1, '+');
		}
	}

	fn put_str(&mut self, row: usize, col: usize, text: &str) {
		for (offset, ch) in text.chars().enumerate() {
			self.put(row, col + offset, ch);
		}
	}

	fn horizontal(&mut self, row: usize, from: usize, to: usize) {
		for col in from..=to {
			self.put(row, col, '-');
		}
	}

	fn vertical(&mut self, col: usize, from: usize, to: usize) {
		for row in from..=to {
			self.put(row, col, '|');
		}
	}

	fn text(&self) -> String {
		self.rows
			.iter()
			.map(|row| row.iter().collect::<String>().trim_end().to_string())
			.collect::<Vec<_>>()
			.join("\n")
	}
}

/// The neighbourhood as box characters: the entity in the middle, its aliases under it, the
/// relations around it, each with its verb, its date and its citation.
pub(crate) fn drawing(hood: &Neighbourhood) -> String {
	let center = hood.start.entity.id;
	let middle = Panel::new({
		let mut lines = vec![cut(
			&format!(
				"#{} {} {}",
				hood.start.entity.id, hood.start.entity.kind, hood.start.entity.name
			),
			LINE_MAX,
		)];
		if !hood.start.aliases.is_empty() {
			lines.push(cut(
				&format!("also: {}", hood.start.aliases.join(", ")),
				LINE_MAX,
			));
		}
		if !hood.start.entity.note.is_empty() {
			lines.push(cut(&format!("noted: {}", hood.start.entity.note), LINE_MAX));
		}
		lines.push(format!("from [S{}]", hood.start.entity.source_id));
		lines
	});
	let mut incoming: Vec<&RelationLine> = Vec::new();
	let mut outgoing: Vec<&RelationLine> = Vec::new();
	for line in &hood.relations {
		if line.relation.to_id == center {
			incoming.push(line);
		} else if line.relation.from_id == center {
			outgoing.push(line);
		}
	}
	let relation_panel = |line: &RelationLine| {
		let (id, name, kind) = line.other(center);
		Panel::new(vec![
			cut(&format!("#{id} {kind} {name}"), LINE_MAX),
			cut(
				&format!(
					"{} · {} · [S{}]",
					line.relation.verb,
					line.date(),
					line.relation.source_id
				),
				LINE_MAX,
			),
		])
	};
	let left: Vec<Panel> = incoming.iter().map(|line| relation_panel(line)).collect();
	let right: Vec<Panel> = outgoing.iter().map(|line| relation_panel(line)).collect();
	let stack_height = |panels: &[Panel]| {
		if panels.is_empty() {
			0
		} else {
			panels.len() * (REL_BOX_HEIGHT + 1) - 1
		}
	};
	let (left_h, right_h, middle_h) =
		(stack_height(&left), stack_height(&right), middle.height());
	let total = left_h.max(right_h).max(middle_h);
	// A box of width w takes w + 2 columns: the borders on both sides.
	let left_w = left.iter().map(|panel| panel.width).max().unwrap_or(0);
	let right_w = right.iter().map(|panel| panel.width).max().unwrap_or(0);
	let cols = if left.is_empty() { 0 } else { left_w + 2 + GAP }
		+ middle.width
		+ 2
		+ if right.is_empty() {
			0
		} else {
			GAP + right_w + 2
		};
	let mut grid = Grid::new(total, cols.max(1));
	let offset = |height: usize| (total - height) / 2;
	let middle_top = offset(middle_h);
	let mid_x = if left.is_empty() { 0 } else { left_w + 2 + GAP };
	let right_x = mid_x + middle.width + 2 + if right.is_empty() { 0 } else { GAP };
	grid.box_at(middle_top, mid_x, &middle);
	// The row a connector runs along: the middle row of the middle box.
	let middle_center = middle_top + middle.height() / 2;
	if !left.is_empty() {
		// The spine stands in the middle of the gap; every connector joins it, and from it one
		// line reaches the middle box.
		let spine = left_w + 2 + GAP / 2;
		let top = offset(left_h);
		for (at, panel) in left.iter().enumerate() {
			let box_top = top + at * (REL_BOX_HEIGHT + 1);
			grid.box_at(box_top, 0, panel);
			// The row the connector leaves from: a content row of the box.
			let connector = box_top + REL_BOX_HEIGHT / 2;
			grid.horizontal(connector, left_w + 1, spine);
			if connector < middle_center {
				grid.vertical(spine, connector + 1, middle_center);
			} else if connector > middle_center {
				grid.vertical(spine, middle_center, connector - 1);
			}
			grid.horizontal(middle_center, spine + 1, mid_x - 1);
		}
	}
	if !right.is_empty() {
		let spine = mid_x + middle.width + 1 + GAP / 2;
		let top = offset(right_h);
		for (at, panel) in right.iter().enumerate() {
			let box_top = top + at * (REL_BOX_HEIGHT + 1);
			grid.box_at(box_top, right_x, panel);
			let connector = box_top + REL_BOX_HEIGHT / 2;
			grid.horizontal(connector, spine, right_x);
			if connector < middle_center {
				grid.vertical(spine, connector + 1, middle_center);
			} else if connector > middle_center {
				grid.vertical(spine, middle_center, connector - 1);
			}
			grid.horizontal(middle_center, mid_x + middle.width + 1, spine - 1);
		}
	}
	grid.text()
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
pub(crate) fn export_markdown(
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

#[cfg(test)]
mod tests {
	use super::*;
	use crate::loop_v1::memory::{DossierEntity, DossierRelation};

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
			markdown.contains(
				"A missing link means none was kept, and nothing here names a suspect."
			),
			"{markdown}"
		);
		assert!(markdown.contains(
			"| 12 | person | Ada Kernel | A. Kernel | named in the filing | [S5] |"
		));
		assert!(markdown.contains(
			"| #12 Ada Kernel | owns | #13 Kernel Systems | 2019-06-01 |  | [S7] |"
		));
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
}
