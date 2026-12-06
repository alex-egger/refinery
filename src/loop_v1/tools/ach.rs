//! `ach`: the analysis of competing hypotheses, scored in the file.
//!
//! A question is opened with the hypotheses that could answer it. Evidence is added a row at a
//! time, and no row is written without the stored source it stands on: `source` is a citation
//! such as `[S12]`. Every cell is rated on Heuer's scale, 2 very inconsistent to -2 very
//! consistent, and `show` totals each hypothesis's inconsistencies — the lowest total leads. A
//! rating is the analyst's judgement, written down so that it can be argued with; the numbers
//! never call a hypothesis true. The method names no one a suspect on open evidence.

use std::sync::Arc;

use rig::tool::{Tool, ToolContext, ToolExecutionError};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::loop_v1::memory::{AchMatrix, Store, closed_reason, counted, now, open_store};

/// The most characters a question holds.
const QUESTION: usize = 200;
/// The most characters one hypothesis holds.
const HYPOTHESIS: usize = 120;
/// The fewest hypotheses a matrix has: two at least, for them to compete.
const FEWEST_HYPOTHESES: usize = 2;
/// The most hypotheses one matrix holds; more will not read across a row.
const MOST_HYPOTHESES: usize = 8;
/// The most characters one evidence row holds.
const EVIDENCE: usize = 300;
/// The most characters the note of a rating holds.
const NOTE: usize = 200;
/// The most pieces of evidence named in a row's label.
const ROW_TEXT: usize = 48;
/// The most cells whose overturn is listed before the answer counts the rest.
const OVERTURNING_SHOWN: usize = 5;
/// The label of the grid's totals row.
const TOTAL_ROW: &str = "total";

#[derive(Debug, Clone, Default, Deserialize)]
pub struct AchArgs {
	/// `open`: a matrix over a question. `evidence`: a row that cites a stored source. `rate`: a
	/// cell's rating. `show`: the matrix with its totals.
	pub action: String,
	/// For `open`: the question the hypotheses compete over.
	pub question: Option<String>,
	/// For `open`: the hypotheses, two to eight, one line each.
	pub hypotheses: Option<Vec<String>>,
	/// The matrix's number, as `open` named it. `show` takes the latest when it is left out.
	pub matrix: Option<i64>,
	/// For `evidence`: what the source says, in one line.
	pub text: Option<String>,
	/// For `evidence`: the citation the row stands on, as `[S12]`. No row is written without one.
	pub source: Option<String>,
	/// For `rate`: the evidence row's number in the matrix.
	pub evidence: Option<i64>,
	/// For `rate`: the hypothesis's number in the matrix.
	pub hypothesis: Option<i64>,
	/// For `rate`: -2 very consistent, -1 consistent, 0 neutral, 1 inconsistent, 2 very
	/// inconsistent.
	pub score: Option<i64>,
	/// For `rate`: why the cell reads as it does, so the judgement can be argued with.
	pub note: Option<String>,
}

pub struct Ach;

impl Tool for Ach {
	const NAME: &'static str = "ach";
	type Error = ToolExecutionError;
	type Args = AchArgs;
	type Output = String;

	fn description(&self) -> String {
		"Analysis of competing hypotheses: open a matrix over a question, add evidence rows that \
		 each cite a stored source, rate every cell from -2 very consistent to +2 very \
		 inconsistent, and show totals each hypothesis's inconsistencies — the lowest total \
		 leads, and a rating is the analyst's judgement, written down to be argued with, never a \
		 verdict that a hypothesis is true. The method names no one a suspect on open evidence."
			.to_string()
	}

	fn parameters(&self) -> Value {
		json!({"type":"object","required":["action"],"properties":{
			"action":{"type":"string","description":"open, evidence, rate or show"},
			"question":{"type":"string","description":"For open: the question the hypotheses compete over"},
			"hypotheses":{"type":"array","items":{"type":"string"},"description":"For open: two to eight hypotheses, one line each"},
			"matrix":{"type":"integer","description":"The matrix's number, as open named it; show takes the latest when omitted"},
			"text":{"type":"string","description":"For evidence: what the source says, in one line"},
			"source":{"type":"string","description":"For evidence: the citation the row stands on, as [S12] — no row is written without one"},
			"evidence":{"type":"integer","description":"For rate: the evidence row's number in the matrix"},
			"hypothesis":{"type":"integer","description":"For rate: the hypothesis's number in the matrix"},
			"score":{"type":"integer","description":"For rate: -2 very consistent to 2 very inconsistent, 0 neutral"},
			"note":{"type":"string","description":"For rate: why the cell reads as it does"}
		}})
	}

	async fn call(
		&self,
		_ctx: &mut ToolContext,
		args: Self::Args,
	) -> Result<String, Self::Error> {
		ach_in(&args, By::Model, open_store()).await
	}
}

/// Who wrote a rating: the model, through the tool; you, through `/ach rate`, which overrides.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum By {
	Model,
	User,
}

impl By {
	/// The word the file keeps.
	pub(crate) fn word(self) -> &'static str {
		match self {
			Self::Model => "model",
			Self::User => "user",
		}
	}

	/// Who the answer says set it.
	fn said(self) -> &'static str {
		match self {
			Self::Model => "set by the model",
			Self::User => "set by you",
		}
	}
}

fn refused(text: String) -> ToolExecutionError {
	ToolExecutionError::other(text)
}

// ---------------------------------------------------------------------------------------
// The arithmetic, in pure functions over the cells alone
// ---------------------------------------------------------------------------------------

/// A matrix scored as Heuer scores it: a hypothesis's inconsistency is the sum of the positive
/// ratings against it, and the least inconsistent leads. Nothing here says the leader is true.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Scored {
	/// The sum of the positive ratings against each hypothesis, in column order.
	pub totals: Vec<i64>,
	/// The column that leads: the first of the lowest totals.
	pub leader: usize,
	/// Whether the leader's total is shared with another column.
	pub tied: bool,
}

/// Score the cells: one row of effective scores an evidence row, one column a hypothesis, an
/// unrated cell counting as 0 (neutral). `columns` is how many hypotheses there are, which a
/// matrix with no evidence yet still has.
pub(crate) fn scored(cells: &[Vec<i64>], columns: usize) -> Scored {
	let mut totals = vec![0i64; columns];
	for line in cells {
		for (column, score) in line.iter().enumerate() {
			if *score > 0 {
				totals[column] += score;
			}
		}
	}
	let lowest = totals.iter().min().copied().unwrap_or(0);
	let leader = totals
		.iter()
		.position(|total| *total == lowest)
		.unwrap_or(0);
	let tied = totals.iter().filter(|total| **total == lowest).count() > 1;
	Scored {
		totals,
		leader,
		tied,
	}
}

/// How many columns the cells stand in: the width of their rows.
fn width_of(cells: &[Vec<i64>]) -> usize {
	cells.first().map_or(0, |line| line.len())
}

/// The evidence rows whose absence alone changes the leader: for each, the row and the hypothesis
/// that would lead without it.
pub(crate) fn rows_that_change_the_leader(cells: &[Vec<i64>]) -> Vec<(usize, usize)> {
	let mut changing = Vec::new();
	if cells.len() <= 1 {
		// Without the only row there is nothing to compare the leader against.
		return changing;
	}
	let leader = scored(cells, width_of(cells)).leader;
	for row in 0..cells.len() {
		let without: Vec<Vec<i64>> = cells
			.iter()
			.enumerate()
			.filter(|(at, _)| *at != row)
			.map(|(_, line)| line.clone())
			.collect();
		let without = scored(&without, width_of(cells)).leader;
		if without != leader {
			changing.push((row, without));
		}
	}
	changing
}

/// The cells where one rating alone would put another column in front: for each, the row, the
/// column, a score that would do it, and the column that would then lead. When several scores
/// would, the first tried is named, from -2 through 2.
pub(crate) fn cells_that_overturn(cells: &[Vec<i64>]) -> Vec<(usize, usize, i64, usize)> {
	let columns = width_of(cells);
	let leader = scored(cells, columns).leader;
	let mut overturning = Vec::new();
	for (row, line) in cells.iter().enumerate() {
		for (column, current) in line.iter().enumerate() {
			for candidate in [-2i64, -1, 0, 1, 2] {
				if candidate == *current {
					continue;
				}
				let mut tried = cells.to_vec();
				tried[row][column] = candidate;
				let would_lead = scored(&tried, columns).leader;
				if would_lead != leader {
					overturning.push((row, column, candidate, would_lead));
					break;
				}
			}
		}
	}
	overturning
}

/// The evidence rows that discriminate nothing: the same effective score in every column.
pub(crate) fn flat_rows(cells: &[Vec<i64>]) -> Vec<usize> {
	cells
		.iter()
		.enumerate()
		.filter(|(_, line)| line.windows(2).all(|pair| pair[0] == pair[1]))
		.map(|(row, _)| row)
		.collect()
}

// ---------------------------------------------------------------------------------------
// The matrix laid out, for the tool's answer and the `/ach` panel alike
// ---------------------------------------------------------------------------------------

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
fn cell_text(score: i64) -> String {
	match score {
		0 => "0".to_string(),
		n if n > 0 => format!("+{n}"),
		n => format!("{n}"),
	}
}

/// What a rating means, as Heuer's scale words it.
fn score_word(score: i64) -> &'static str {
	match score {
		2 => "very inconsistent",
		1 => "inconsistent",
		-1 => "consistent",
		-2 => "very consistent",
		_ => "neutral",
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

/// The matrix as the tool's `show` answers it.
fn show_text(matrix: &AchMatrix, when: &str) -> String {
	let laid = layout(matrix);
	let mut out = format!(
		"ach: matrix #{} · \"{}\" · {} hypotheses · {} · shown {}\n\n",
		matrix.id,
		laid.question,
		matrix.hypotheses.len(),
		counted(matrix.evidence.len() as i64, "evidence row"),
		when
	);
	let mut head = format!("{:width$}  ", "", width = laid.width);
	for (at, column) in laid.columns.iter().enumerate() {
		head.push_str(&format!("{:<cw$}  ", column, cw = laid.columns_width[at]));
	}
	out.push_str(head.trim_end());
	out.push('\n');
	for (label, cells) in &laid.rows {
		let mut line = format!("{:<width$}  ", label, width = laid.width);
		for (at, cell) in cells.iter().enumerate() {
			line.push_str(&format!("{:>cw$}  ", cell, cw = laid.columns_width[at]));
		}
		out.push_str(line.trim_end());
		out.push('\n');
	}
	let mut line = format!("{:<width$}  ", TOTAL_ROW, width = laid.width);
	for (at, total) in laid.totals.iter().enumerate() {
		line.push_str(&format!(
			"{:>cw$}  ",
			total.to_string(),
			cw = laid.columns_width[at]
		));
	}
	out.push_str(line.trim_end());
	out.push_str("\n\n");
	let mut total_line = totals_line(&laid.totals, laid.leader, laid.tied);
	if matrix.evidence.is_empty() {
		total_line.push_str(" · no evidence yet");
	}
	out.push_str(&total_line);
	out.push('\n');
	for line in diagnostics(matrix, &matrix.cells()) {
		out.push_str(&line);
		out.push('\n');
	}
	out
}

// ---------------------------------------------------------------------------------------
// The actions
// ---------------------------------------------------------------------------------------

/// The tool's answer for one store, so a test can give its own. `by` is who writes a rating: the
/// model here, you through `/ach rate`, which overrides.
pub(crate) async fn ach_in(
	args: &AchArgs,
	by: By,
	store: Option<Arc<Store>>,
) -> Result<String, ToolExecutionError> {
	let Some(store) = store else {
		return Err(refused(format!("ach: {}", closed_reason())));
	};
	match args.action.trim().to_ascii_lowercase().as_str() {
		"open" => open_in(args, &store).await,
		"evidence" => evidence_in(args, &store).await,
		"rate" => rate_in(args, by, &store).await,
		"show" => show_in(args, &store).await,
		_ => Err(refused(format!(
			"action is open, evidence, rate or show, not {:?}",
			args.action.trim()
		))),
	}
}

/// A number a call names, when it names one.
fn number(value: Option<i64>, wanted: &str) -> Result<i64, ToolExecutionError> {
	value.ok_or_else(|| refused(wanted.to_string()))
}

/// One line of a call: trimmed, its length kept, its control characters refused. `wanted` is what
/// the answer asks for when the line is missing or blank.
fn one_line(
	value: Option<&String>,
	most: usize,
	name: &str,
	wanted: &str,
) -> Result<String, ToolExecutionError> {
	let text = value.map(String::as_str).unwrap_or_default().trim();
	if text.is_empty() {
		return Err(refused(wanted.to_string()));
	}
	if text.chars().count() > most || text.chars().any(char::is_control) {
		return Err(refused(format!(
			"{name} is at most {most} characters on one line, not {text:?}"
		)));
	}
	Ok(text.to_string())
}

/// The source a citation names: `[S12]`, `S12` or `12`.
fn citation(value: Option<&str>) -> Option<i64> {
	let text = value?.trim();
	let inner = text
		.strip_prefix('[')
		.and_then(|rest| rest.strip_suffix(']'))
		.unwrap_or(text);
	let number = inner.strip_prefix(['S', 's']).unwrap_or(inner);
	number.parse::<i64>().ok().filter(|id| *id > 0)
}

async fn open_in(args: &AchArgs, store: &Store) -> Result<String, ToolExecutionError> {
	let question = one_line(
		args.question.as_ref(),
		QUESTION,
		"question",
		"open needs the `question`: what the hypotheses compete over",
	)?;
	let Some(hypotheses) = &args.hypotheses else {
		return Err(refused(
			"open needs the `hypotheses`: two to eight, one line each".to_string(),
		));
	};
	let mut texts = Vec::new();
	for hypothesis in hypotheses {
		texts.push(one_line(
			Some(hypothesis),
			HYPOTHESIS,
			"hypothesis",
			"open needs the `hypotheses`: two to eight, one line each",
		)?);
	}
	if !(FEWEST_HYPOTHESES..=MOST_HYPOTHESES).contains(&texts.len()) {
		return Err(refused(format!(
			"open takes two to eight hypotheses, not {}",
			texts.len()
		)));
	}
	let id = store
		.ach_open(&question, &texts)
		.await
		.map_err(|error| refused(format!("the matrix could not be kept: {error}")))?;
	let mut out = format!(
		"ach: matrix #{id} opened · \"{question}\" · {} hypotheses · opened {}\n",
		texts.len(),
		now()
	);
	for (at, text) in texts.iter().enumerate() {
		out.push_str(&format!("  H{} {text}\n", at + 1));
	}
	out.push_str(
		"add evidence with action evidence — every row cites a stored source, as [S12] — and \
		 rate its cells with action rate; show totals the matrix. A rating is a judgement \
		 written down to be argued with, and the numbers never call a hypothesis true\n",
	);
	Ok(out)
}

async fn evidence_in(args: &AchArgs, store: &Store) -> Result<String, ToolExecutionError> {
	let matrix = number(
		args.matrix,
		"evidence needs the `matrix`: the number `open` named",
	)?;
	let text = one_line(
		args.text.as_ref(),
		EVIDENCE,
		"text",
		"evidence needs the `text`: what the source says, in one line",
	)?;
	let cited = match args
		.source
		.as_deref()
		.map(str::trim)
		.filter(|said| !said.is_empty())
	{
		None => {
			return Err(refused(
				"evidence needs the `source`: the citation the row stands on, as [S12] — no row \
				 is written without one"
					.to_string(),
			));
		}
		Some(said) => match citation(Some(said)) {
			Some(id) => id,
			None => {
				return Err(refused(format!(
					"source is one citation, as [S12], not {said:?}"
				)));
			}
		},
	};
	if store
		.ach_matrix(matrix)
		.await
		.map_err(|error| refused(format!("the matrix could not be read: {error}")))?
		.is_none()
	{
		return Err(refused(format!("there is no matrix #{matrix} here")));
	}
	let stored = match store
		.by_id(cited)
		.await
		.map_err(|error| refused(format!("the sources could not be read: {error}")))?
	{
		Some(stored) => stored,
		None => {
			// The sentence the citation check uses for a dangling one.
			return Err(refused(format!("[S{cited}] is not a stored source")));
		}
	};
	let row = store
		.ach_add_evidence(matrix, &text, cited)
		.await
		.map_err(|error| refused(format!("the evidence row could not be kept: {error}")))?;
	Ok(format!(
		"ach: matrix #{matrix} evidence E{row} · \"{text}\" · {} · added {}\nrate its cells with \
		 action rate: -2 finds a row very consistent with a hypothesis, 0 neutral, +2 very \
		 inconsistent; show totals the matrix\n",
		stored.source.line(),
		now()
	))
}

async fn rate_in(args: &AchArgs, by: By, store: &Store) -> Result<String, ToolExecutionError> {
	let matrix = number(
		args.matrix,
		"rate needs the `matrix`: the number `open` named",
	)?;
	let evidence = number(
		args.evidence,
		"rate needs the `evidence`: the row's number in the matrix",
	)?;
	let hypothesis = number(
		args.hypothesis,
		"rate needs the `hypothesis`: the column's number in the matrix",
	)?;
	let score = args.score.ok_or_else(|| {
		refused(
			"rate needs the `score`: -2 very consistent to 2 very inconsistent".to_string(),
		)
	})?;
	if !(-2..=2).contains(&score) {
		return Err(refused(format!(
			"score is -2 (very consistent) to 2 (very inconsistent), not {score}"
		)));
	}
	let note = match args.note.as_deref().map(str::trim) {
		None | Some("") => String::new(),
		Some(note) if note.chars().count() > NOTE || note.chars().any(char::is_control) => {
			return Err(refused(format!(
				"note is at most {NOTE} characters on one line, not {note:?}"
			)));
		}
		Some(note) => note.to_string(),
	};
	let found = store
		.ach_matrix(matrix)
		.await
		.map_err(|error| refused(format!("the matrix could not be read: {error}")))?
		.ok_or_else(|| refused(format!("there is no matrix #{matrix} here")))?;
	if !found.evidence.iter().any(|row| row.number == evidence) {
		return Err(refused(format!(
			"matrix #{matrix} has no evidence row {evidence}; show lists the rows"
		)));
	}
	if !found
		.hypotheses
		.iter()
		.any(|column| column.number == hypothesis)
	{
		return Err(refused(format!(
			"matrix #{matrix} has no hypothesis {hypothesis}; show names the columns"
		)));
	}
	let kept = store
		.ach_set_rating(matrix, evidence, hypothesis, score, &note, by.word())
		.await
		.map_err(|error| refused(format!("the rating could not be kept: {error}")))?;
	if !kept {
		return Err(refused(format!(
			"matrix #{matrix} has no cell E{evidence}×H{hypothesis}"
		)));
	}
	Ok(format!(
		"ach: matrix #{matrix} E{evidence}×H{hypothesis} rated {} ({}) · {}{} · a rating is a \
		 judgement written down to be argued with, not a verdict; show totals the matrix\n",
		cell_text(score),
		score_word(score),
		by.said(),
		if note.is_empty() {
			String::new()
		} else {
			format!(" · \"{note}\"")
		}
	))
}

async fn show_in(args: &AchArgs, store: &Store) -> Result<String, ToolExecutionError> {
	let id =
		match args.matrix {
			Some(id) => id,
			None => {
				match store.ach_latest().await.map_err(|error| {
					refused(format!("the matrix could not be read: {error}"))
				})? {
					Some(id) => id,
					None => {
						return Ok(
						"ach: no matrix is open yet; action open starts one with a question and \
						 two to eight hypotheses\n"
							.to_string(),
					);
					}
				}
			}
		};
	let matrix = store
		.ach_matrix(id)
		.await
		.map_err(|error| refused(format!("the matrix could not be read: {error}")))?
		.ok_or_else(|| refused(format!("there is no matrix #{id} here")))?;
	Ok(show_text(&matrix, &now()))
}

#[cfg(test)]
mod tests {
	use sqlx::SqlitePool;

	use super::*;
	use crate::loop_v1::memory::{NewSource, Origin, Unit};

	fn app(pool: SqlitePool) -> Store {
		Store::on(pool, "/work/app")
	}

	async fn keep(store: &Store, title: &str) -> i64 {
		store
			.put(&NewSource {
				url: &format!("https://a.test/{title}"),
				final_url: &format!("https://a.test/{title}"),
				origin: Origin::Web,
				published_at: "",
				path: "",
				title,
				content_type: "text/html",
				sha256: "0000".to_string(),
				status: 200,
				bytes: 100,
				units: vec![Unit {
					label: "block 1".to_string(),
					text: "what the page says".to_string(),
				}],
			})
			.await
			.unwrap()
	}

	fn args(action: &str) -> AchArgs {
		AchArgs {
			action: action.to_string(),
			..Default::default()
		}
	}

	fn says<T: std::fmt::Debug>(result: Result<T, ToolExecutionError>) -> String {
		match result {
			Ok(found) => panic!("the call was followed: {found:?}"),
			Err(error) => error.to_string(),
		}
	}

	#[test]
	fn a_small_matrix_is_scored_by_its_inconsistencies_and_the_fewest_lead() {
		let first = scored(&[vec![2, 0, -2], vec![1, -1, 0], vec![0, 0, 0]], 3);
		assert_eq!(first.totals, vec![3, 0, 0], "only the positives count");
		assert_eq!(first.leader, 1, "the first of the lowest totals leads");
		assert!(first.tied, "the lowest total is shared");
		let alone = scored(&[vec![0, 2], vec![1, 1]], 2);
		assert_eq!(alone.totals, vec![1, 3]);
		assert_eq!((alone.leader, alone.tied), (0, false));
	}

	#[test]
	fn the_row_and_the_cell_that_change_the_leader_are_found_and_the_flat_rows_with_them() {
		// H2 leads: 3 against H1's 4. The first row is flat, the third is the one that holds the
		// race close, and a single very-consistent rating on the second row hands H1 the lead.
		let cells = vec![vec![2, 2], vec![2, 0], vec![0, 1]];
		assert_eq!(scored(&cells, 2).leader, 1);
		assert_eq!(rows_that_change_the_leader(&cells), vec![(1, 0)]);
		assert_eq!(flat_rows(&cells), vec![0]);
		let overturning = cells_that_overturn(&cells);
		assert!(
			overturning.contains(&(1, 0, -2, 0)),
			"E2×H1 at -2 hands H1 the lead: {overturning:?}"
		);
		// A wide gap is not closed by one cell: H2 sits five rows deep at +2, and no single
		// rating pulls it under H1's total.
		assert!(
			cells_that_overturn(&[vec![0, 2], vec![0, 2], vec![0, 2], vec![0, 2], vec![0, 2]])
				.is_empty()
		);
	}

	#[test]
	fn a_citation_is_read_and_one_that_is_not_one_is_not() {
		assert_eq!(citation(Some("[S12]")), Some(12));
		assert_eq!(citation(Some("S12")), Some(12));
		assert_eq!(citation(Some(" 12 ")), Some(12));
		assert_eq!(citation(Some("[s3]")), Some(3));
		assert_eq!(citation(Some("[S12, S13]")), None);
		assert_eq!(citation(Some("twelve")), None);
		assert_eq!(citation(Some("")), None);
		assert_eq!(citation(None), None);
	}

	#[sqlx::test]
	async fn a_matrix_is_opened_evidence_added_rated_and_shown_with_its_totals(
		pool: SqlitePool,
	) {
		let store = Arc::new(app(pool));
		let snapshot = keep(&store, "Rail movement").await;
		let open = AchArgs {
			question: Some("Is the exercise a prelude?".to_string()),
			hypotheses: Some(vec![
				"a drill".to_string(),
				"a probe".to_string(),
				"signalling".to_string(),
			]),
			..args("open")
		};
		let opened = ach_in(&open, By::Model, Some(Arc::clone(&store)))
			.await
			.unwrap_or_else(|error| panic!("{error}"));
		assert!(
			opened.starts_with(
				"ach: matrix #1 opened · \"Is the exercise a prelude?\" · 3 hypotheses · opened "
			),
			"{opened}"
		);
		assert!(opened.contains("  H1 a drill\n"), "{opened}");
		assert!(
			opened.contains("the numbers never call a hypothesis true"),
			"{opened}"
		);

		let evidence = AchArgs {
			matrix: Some(1),
			text: Some("two battalions at the railhead".to_string()),
			source: Some(format!("[S{snapshot}]")),
			..args("evidence")
		};
		let added = ach_in(&evidence, By::Model, Some(Arc::clone(&store)))
			.await
			.unwrap_or_else(|error| panic!("{error}"));
		assert!(
			added.contains(&format!(
				"ach: matrix #1 evidence E1 · \"two battalions at the railhead\" · [S{snapshot}] \
				 Rail movement · https://a.test/Rail movement · web · fetched "
			)),
			"{added}"
		);

		let rate = AchArgs {
			matrix: Some(1),
			evidence: Some(1),
			hypothesis: Some(1),
			score: Some(2),
			note: Some("tracks point their way".to_string()),
			..args("rate")
		};
		assert_eq!(
			ach_in(&rate, By::Model, Some(store.clone()))
				.await
				.unwrap_or_else(|error| panic!("{error}")),
			"ach: matrix #1 E1×H1 rated +2 (very inconsistent) · set by the model · \"tracks \
			 point their way\" · a rating is a judgement written down to be argued with, not a \
			 verdict; show totals the matrix\n"
		);
		// Another cell of the first row, so that a single hypothesis leads on the fewest
		// inconsistencies.
		let rated = AchArgs {
			matrix: Some(1),
			evidence: Some(1),
			hypothesis: Some(3),
			score: Some(1),
			..args("rate")
		};
		ach_in(&rated, By::Model, Some(store.clone()))
			.await
			.unwrap_or_else(|error| panic!("{error}"));
		let second_row = AchArgs {
			matrix: Some(1),
			text: Some("leave cancelled over the exercise window".to_string()),
			source: Some(format!("[S{snapshot}]")),
			..args("evidence")
		};
		ach_in(&second_row, By::Model, Some(store.clone()))
			.await
			.unwrap_or_else(|error| panic!("{error}"));
		let rated = AchArgs {
			matrix: Some(1),
			evidence: Some(2),
			hypothesis: Some(2),
			score: Some(-1),
			note: Some("a drill would not close the leave".to_string()),
			..args("rate")
		};
		ach_in(&rated, By::Model, Some(store.clone()))
			.await
			.unwrap_or_else(|error| panic!("{error}"));

		let shown = ach_in(&args("show"), By::Model, Some(store.clone()))
			.await
			.unwrap_or_else(|error| panic!("{error}"));
		assert!(
			shown.contains(
				"ach: matrix #1 · \"Is the exercise a prelude?\" · 3 hypotheses · 2 evidence \
				 rows · shown "
			),
			"{shown}"
		);
		let lines: Vec<&str> = shown.lines().collect();
		assert!(
			lines[2].contains("H1 a drill") && lines[2].contains("H3 signalling"),
			"the columns are named: {lines:?}"
		);
		let first_row = lines
			.iter()
			.find(|line| line.starts_with("E1 [S1] two battalions"))
			.unwrap_or_else(|| panic!("the evidence row is drawn: {shown}"));
		assert!(
			first_row.contains("+2") && first_row.contains("·"),
			"{first_row}"
		);
		let second = lines
			.iter()
			.find(|line| line.starts_with("E2 [S1] leave cancelled"))
			.unwrap_or_else(|| panic!("the second row is drawn: {shown}"));
		assert!(second.contains("-1"), "{second}");
		assert!(
			lines.iter().any(|line| line.starts_with(TOTAL_ROW)),
			"the totals row is drawn: {shown}"
		);
		assert!(
			shown.contains(
				"inconsistency totals, the lowest first: H2 0 (leads) · H3 1 · H1 2"
			),
			"{shown}"
		);
		assert!(
			shown.contains("3 cells unrated; they count as 0, neutral"),
			"{shown}"
		);
		assert!(
			shown.contains("leaving out E1 would make H1 lead"),
			"{shown}"
		);
		assert!(
			shown.contains("one cell would overturn the leader:"),
			"{shown}"
		);
		assert!(
			shown.contains("no hypothesis is ever called true"),
			"{shown}"
		);
	}

	#[sqlx::test]
	async fn an_evidence_row_is_not_written_without_a_stored_source(pool: SqlitePool) {
		let store = Arc::new(app(pool));
		let open = AchArgs {
			question: Some("Which flank is thin?".to_string()),
			hypotheses: Some(vec!["north".to_string(), "south".to_string()]),
			..args("open")
		};
		ach_in(&open, By::Model, Some(Arc::clone(&store)))
			.await
			.unwrap_or_else(|error| panic!("{error}"));
		let row = |source: Option<&str>| AchArgs {
			matrix: Some(1),
			text: Some("what the page says".to_string()),
			source: source.map(str::to_string),
			..args("evidence")
		};
		assert_eq!(
			says(ach_in(&row(Some("[S7]")), By::Model, Some(store.clone())).await),
			"[S7] is not a stored source",
			"the citation check's sentence for a dangling one"
		);
		assert!(
			says(ach_in(&row(Some("S1 and S2")), By::Model, Some(store.clone())).await)
				.contains("source is one citation, as [S12], not \"S1 and S2\"")
		);
		assert!(
			says(ach_in(&row(None), By::Model, Some(store.clone())).await)
				.contains("evidence needs the `source`")
		);
		assert_eq!(
			store.ach_matrix(1).await.unwrap().unwrap().evidence.len(),
			0,
			"no row is written without one"
		);
		// The row that is written names the source it stands on.
		let snapshot = keep(&store, "The release").await;
		let added = ach_in(
			&row(Some(&format!("[S{snapshot}]"))),
			By::Model,
			Some(Arc::clone(&store)),
		)
		.await
		.unwrap_or_else(|error| panic!("{error}"));
		assert!(
			added.contains(&format!("[S{snapshot}] The release")),
			"{added}"
		);
	}

	#[sqlx::test]
	async fn a_call_that_cannot_be_followed_says_so_before_anything_is_kept(pool: SqlitePool) {
		let store = Arc::new(app(pool));
		let open = AchArgs {
			question: Some("Which side gives in first?".to_string()),
			hypotheses: Some(vec!["red".to_string(), "blue".to_string()]),
			..args("open")
		};
		ach_in(&open, By::Model, Some(Arc::clone(&store)))
			.await
			.unwrap_or_else(|error| panic!("{error}"));
		// One real row, so that a call for a column that is not there can be told from a call
		// for a row that is not.
		let snapshot = keep(&store, "A briefing").await;
		let evidence = AchArgs {
			matrix: Some(1),
			text: Some("what the page says".to_string()),
			source: Some(format!("[S{snapshot}]")),
			..args("evidence")
		};
		ach_in(&evidence, By::Model, Some(Arc::clone(&store)))
			.await
			.unwrap_or_else(|error| panic!("{error}"));
		let rate =
			|evidence: Option<i64>, hypothesis: Option<i64>, score: Option<i64>| AchArgs {
				matrix: Some(1),
				evidence,
				hypothesis,
				score,
				..args("rate")
			};
		for (call, wanted) in [
			(
				args("mix"),
				"action is open, evidence, rate or show, not \"mix\"",
			),
			(args("open"), "open needs the `question`"),
			(
				AchArgs {
					question: Some("Why?".to_string()),
					hypotheses: Some(vec!["one".to_string()]),
					..args("open")
				},
				"open takes two to eight hypotheses, not 1",
			),
			(
				AchArgs {
					question: Some("Why?".to_string()),
					hypotheses: Some(vec![
						"one".to_string(),
						"two".to_string(),
						"three".to_string(),
						"four".to_string(),
						"five".to_string(),
						"six".to_string(),
						"seven".to_string(),
						"eight".to_string(),
						"nine".to_string(),
					]),
					..args("open")
				},
				"open takes two to eight hypotheses, not 9",
			),
			(
				AchArgs {
					question: Some("Why?".to_string()),
					hypotheses: Some(vec!["one".to_string(), "  ".to_string()]),
					..args("open")
				},
				"open needs the `hypotheses`",
			),
			(args("evidence"), "evidence needs the `matrix`"),
			(
				AchArgs {
					matrix: Some(9),
					text: Some("what the page says".to_string()),
					source: Some("[S1]".to_string()),
					..args("evidence")
				},
				"there is no matrix #9 here",
			),
			(rate(None, Some(1), Some(1)), "rate needs the `evidence`"),
			(rate(Some(1), None, Some(1)), "rate needs the `hypothesis`"),
			(rate(Some(1), Some(1), None), "rate needs the `score`"),
			(
				rate(Some(1), Some(1), Some(3)),
				"score is -2 (very consistent) to 2 (very inconsistent), not 3",
			),
			(
				rate(Some(9), Some(1), Some(1)),
				"matrix #1 has no evidence row 9; show lists the rows",
			),
			(
				rate(Some(1), Some(9), Some(1)),
				"matrix #1 has no hypothesis 9; show names the columns",
			),
			(
				AchArgs {
					matrix: Some(9),
					..args("show")
				},
				"there is no matrix #9 here",
			),
		] {
			assert!(
				says(ach_in(&call, By::Model, Some(store.clone())).await).contains(wanted),
				"{wanted:?}"
			);
		}
	}

	#[sqlx::test]
	async fn the_analyst_s_override_is_written_down_and_show_says_it(pool: SqlitePool) {
		let store = Arc::new(app(pool));
		let open = AchArgs {
			question: Some("Is the convoy coming?".to_string()),
			hypotheses: Some(vec!["yes".to_string(), "no".to_string()]),
			..args("open")
		};
		ach_in(&open, By::Model, Some(Arc::clone(&store)))
			.await
			.unwrap_or_else(|error| panic!("{error}"));
		let snapshot = keep(&store, "Recon photo").await;
		let evidence = AchArgs {
			matrix: Some(1),
			text: Some("tracks at the ford".to_string()),
			source: Some(format!("[S{snapshot}]")),
			..args("evidence")
		};
		ach_in(&evidence, By::Model, Some(Arc::clone(&store)))
			.await
			.unwrap_or_else(|error| panic!("{error}"));
		let model_rate = AchArgs {
			matrix: Some(1),
			evidence: Some(1),
			hypothesis: Some(1),
			score: Some(1),
			note: Some("tracks point their way".to_string()),
			..args("rate")
		};
		ach_in(&model_rate, By::Model, Some(Arc::clone(&store)))
			.await
			.unwrap_or_else(|error| panic!("{error}"));
		// The same cell, judged otherwise by the analyst.
		let mut override_rate = model_rate.clone();
		override_rate.score = Some(-2);
		override_rate.note = Some("the tracks are last week's".to_string());
		let said = ach_in(&override_rate, By::User, Some(store.clone()))
			.await
			.unwrap_or_else(|error| panic!("{error}"));
		assert!(
			said.contains("E1×H1 rated -2 (very consistent) · set by you"),
			"{said}"
		);
		let shown = ach_in(&args("show"), By::Model, Some(store))
			.await
			.unwrap_or_else(|error| panic!("{error}"));
		assert!(
			shown.contains("1 cell overridden by you (/ach rate)"),
			"{shown}"
		);
		assert!(
			shown.contains(
				"inconsistency totals, the lowest first: H1 0 and H2 0 lead together"
			),
			"{shown}"
		);
	}

	#[sqlx::test]
	async fn a_show_with_no_matrix_says_how_one_is_started(pool: SqlitePool) {
		let store = Arc::new(app(pool));
		assert_eq!(
			ach_in(&args("show"), By::Model, Some(store))
				.await
				.unwrap_or_else(|error| panic!("{error}")),
			"ach: no matrix is open yet; action open starts one with a question and two to eight \
			 hypotheses\n"
		);
	}

	#[tokio::test]
	async fn with_no_file_open_the_tool_says_so_in_one_sentence() {
		assert_eq!(
			says(ach_in(&args("show"), By::Model, None).await),
			"ach: the memory file is not open in this run"
		);
	}
}
