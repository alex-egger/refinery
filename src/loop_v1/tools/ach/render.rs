//! The matrix laid out: the fields and their widths, the totals and the diagnostics, so
//! the text answer and the `/ach` panel draw the same grid.

use crate::loop_v1::memory::{AchMatrix, counted};

use super::score::{
	Scored, cells_that_overturn, flat_rows, rows_that_change_the_leader, scored,
};

// ---------------------------------------------------------------------------------------
// The matrix laid out, for the tool's answer and the `/ach` panel alike
// ---------------------------------------------------------------------------------------

/// The most pieces of evidence named in a row's label.
const ROW_TEXT: usize = 48;
/// The most cells whose overturn is listed before the answer counts the rest.
const OVERTURNING_SHOWN: usize = 5;
/// The label of the grid's totals row.
pub(super) const TOTAL_ROW: &str = "total";

/// A matrix laid out for rendering: the fields and their widths, so that the text answer and the
/// panel draw the same grid.
pub(crate) struct Layout {
	/// The question as it was opened with.
	pub question: String,
	/// One field a column: `H2 a probe`.
	pub columns: Vec<String>,
	/// The column that leads, as a position in `columns`.
	pub leader: usize,
	/// Whether the leader's total is shared.
	pub tied: bool,
	/// One entry an evidence row: its label, then one cell a column, `·` where nothing is rated.
	pub rows: Vec<(String, Vec<String>)>,
	/// The inconsistency totals, in column order.
	pub totals: Vec<i64>,
	/// The width of the row-label field.
	pub width: usize,
	/// The width of each column's field, in step with `columns`.
	pub columns_width: Vec<usize>,
}

/// Lay a matrix out. It draws whatever is rated: a matrix with no evidence yet is a header and a
/// totals row of zeros.
pub(crate) fn layout(matrix: &AchMatrix) -> Layout {
	let cells = matrix.cells();
	let Scored {
		totals,
		leader,
		tied,
	} = scored(&cells, matrix.hypotheses.len());
	let columns: Vec<String> = matrix
		.hypotheses
		.iter()
		.map(|hypothesis| format!("H{} {}", hypothesis.number, cut(&hypothesis.text, 24)))
		.collect();
	let rows: Vec<(String, Vec<String>)> = matrix
		.evidence
		.iter()
		.enumerate()
		.map(|(at, row)| {
			let mut label = format!(
				"E{} [S{}] {}",
				row.number,
				row.source_id,
				cut(&row.text, ROW_TEXT)
			);
			if row.source_title.is_none() {
				label.push_str(" · the snapshot is no longer kept");
			}
			let cells_text = cells[at]
				.iter()
				.enumerate()
				.map(|(column, _)| {
					matrix
						.ratings
						.iter()
						.find(|rating| {
							rating.evidence == row.number
								&& rating.hypothesis == matrix.hypotheses[column].number
						})
						.map(|rating| cell_text(rating.score))
						.unwrap_or_else(|| "·".to_string())
				})
				.collect();
			(label, cells_text)
		})
		.collect();
	let width = rows
		.iter()
		.map(|(label, _)| label.chars().count())
		.max()
		.unwrap_or(0)
		.max(TOTAL_ROW.len());
	let columns_width = columns
		.iter()
		.enumerate()
		.map(|(column, label)| {
			let widest = rows
				.iter()
				.map(|(_, cells)| cells[column].chars().count())
				.max()
				.unwrap_or(0);
			label
				.chars()
				.count()
				.max(widest)
				.max(totals[column].to_string().chars().count())
				.max(2)
		})
		.collect();
	Layout {
		question: matrix.question.clone(),
		columns,
		leader,
		tied,
		rows,
		totals,
		width,
		columns_width,
	}
}

/// The totals as a person reads them, the lowest first, the leader named in words.
pub(crate) fn totals_line(totals: &[i64], leader: usize, tied: bool) -> String {
	let mut order: Vec<usize> = (0..totals.len()).collect();
	order.sort_by_key(|column| (totals[*column], *column));
	let front: Vec<String> = order
		.iter()
		.filter(|column| totals[**column] == totals[leader])
		.map(|column| format!("H{} {}", column + 1, totals[*column]))
		.collect();
	let mut line = if tied {
		format!(
			"inconsistency totals, the lowest first: {} lead together",
			list(&front)
		)
	} else {
		format!(
			"inconsistency totals, the lowest first: H{} {} (leads)",
			leader + 1,
			totals[leader]
		)
	};
	for column in order
		.iter()
		.filter(|column| totals[**column] != totals[leader])
	{
		line.push_str(&format!(" · H{} {}", column + 1, totals[*column]));
	}
	line
}

/// The lines under the grid: what discriminates, what would change the leader, what is unrated,
/// and the sentence that keeps the judgement honest.
pub(crate) fn diagnostics(matrix: &AchMatrix, cells: &[Vec<i64>]) -> Vec<String> {
	let mut lines = Vec::new();
	if matrix.evidence.is_empty() {
		return lines;
	}
	let flat = flat_rows(cells);
	if flat.is_empty() {
		lines.push("every evidence row discriminates something".to_string());
	} else {
		let named: Vec<String> = flat
			.iter()
			.map(|&at| {
				let row = &matrix.evidence[at];
				if matrix.rated(row.number) {
					format!("E{} (the same score in every column)", row.number)
				} else {
					format!("E{} (nothing rated there yet)", row.number)
				}
			})
			.collect();
		lines.push(format!(
			"rows that discriminate nothing: {}",
			named.join(" · ")
		));
	}
	let changing = rows_that_change_the_leader(cells);
	if changing.is_empty() {
		lines.push("no single evidence row changes the leader".to_string());
	} else {
		let named: Vec<String> = changing
			.iter()
			.map(|(row, would_lead)| {
				format!(
					"leaving out E{} would make H{} lead",
					matrix.evidence[*row].number, matrix.hypotheses[*would_lead].number
				)
			})
			.collect();
		lines.push(named.join(" · "));
	}
	let overturning = cells_that_overturn(cells);
	if overturning.is_empty() {
		lines.push("no single cell overturns the leader".to_string());
	} else {
		let named: Vec<String> = overturning
			.iter()
			.take(OVERTURNING_SHOWN)
			.map(|(row, column, score, would_lead)| {
				format!(
					"E{}×H{} at {} would put H{} in front",
					matrix.evidence[*row].number,
					matrix.hypotheses[*column].number,
					cell_text(*score),
					matrix.hypotheses[*would_lead].number
				)
			})
			.collect();
		let mut line = format!("one cell would overturn the leader: {}", named.join(" · "));
		let more = overturning.len() - named.len();
		if more > 0 {
			line.push_str(&format!(" · and {} more cells like those", more));
		}
		lines.push(line);
	}
	let unrated = matrix.hypotheses.len() * matrix.evidence.len() - matrix.ratings.len();
	if unrated > 0 {
		lines.push(format!(
			"{} unrated; {} count{} as 0, neutral",
			counted(unrated as i64, "cell"),
			if unrated == 1 { "it" } else { "they" },
			if unrated == 1 { "s" } else { "" },
		));
	}
	let overridden = matrix.overridden();
	if overridden > 0 {
		lines.push(format!(
			"{} overridden by you (/ach rate)",
			counted(overridden as i64, "cell")
		));
	}
	lines.push(
		"the scores are the analyst's judgement, written down so they can be argued with; the \
		 lowest total is the least inconsistent hypothesis, and no hypothesis is ever called true"
			.to_string(),
	);
	lines
}

/// A rating as it is written in a cell: `+2`, `0`, `-1`.
pub(super) fn cell_text(score: i64) -> String {
	match score {
		0 => "0".to_string(),
		n if n > 0 => format!("+{n}"),
		n => format!("{n}"),
	}
}

/// `a, b and c`, as a sentence lists them.
fn list(parts: &[String]) -> String {
	match parts {
		[] => String::new(),
		[one] => one.clone(),
		_ => format!(
			"{} and {}",
			parts[..parts.len() - 1].join(", "),
			parts[parts.len() - 1]
		),
	}
}

fn cut(text: &str, most: usize) -> String {
	let mut cut: String = text.chars().take(most).collect();
	if cut.chars().count() < text.chars().count() {
		cut.push('…');
	}
	cut
}
