//! `/dossier <name>`: the neighbourhood of the named entity at one link, drawn in box
//! characters: the entity in the middle, the relations around it.

use ratatui::{
	style::Style,
	text::{Line, Span},
};

use super::help;

use crate::{
	AnyError, Result,
	loop_v1::{
		memory::{Neighbourhood, RelationLine, resolve_entity},
		tui::{InlineTui, theme::TEXT_MUTED},
	},
};

/// The most characters of one line inside a box of the drawing.
const LINE_MAX: usize = 44;
/// The space between the columns of the drawing.
const GAP: usize = 3;
/// The lines of a relation box: two borders around its two lines.
const REL_BOX_HEIGHT: usize = 4;

/// `/dossier <name>`: the neighbourhood at one link, drawn.
pub(super) async fn draw(
	tui: &mut InlineTui,
	store: &std::sync::Arc<crate::loop_v1::memory::Store>,
	word: &str,
) -> Result<()> {
	// A name that resolves to nothing is a card, not a crash: an `Err` out of a slash command is
	// fatal to the terminal.
	let start = match resolve_entity(store, word, "dossier_add").await {
		Ok(start) => start,
		Err(error) => return tui.commit_error(&error.to_string()),
	};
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
pub(super) fn drawing(hood: &Neighbourhood) -> String {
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
