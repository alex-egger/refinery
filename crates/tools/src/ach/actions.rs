//! The four actions — open, evidence, rate and show — with the helpers that read a
//! call's numbers, its lines and its citation, and the text the show action answers.

use std::sync::Arc;

use rig::tool::ToolExecutionError;

use refinery_memory::{AchMatrix, Store, closed_reason, counted, now};

use super::render::{TOTAL_ROW, cell_text, diagnostics, layout, totals_line};
use super::{AchArgs, By};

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

fn refused(text: String) -> ToolExecutionError {
	ToolExecutionError::other(text)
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
pub fn ach_in<'a>(
	args: &'a AchArgs,
	by: By,
	store: Option<Arc<Store>>,
) -> refinery_base::BoxedFuture<'a, Result<String, ToolExecutionError>> {
	std::boxed::Box::pin(ach_in_chain(args, by, store))
}

async fn ach_in_chain(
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
pub(super) fn citation(value: Option<&str>) -> Option<i64> {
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
