//! `/ach`: the latest matrix, drawn with the numbers in its cells and the leader marked, and the
//! rating you can override.

use std::sync::Arc;

use ratatui::{
	style::{Modifier, Style},
	text::{Line, Span},
};

use refinery_base::Result;
use refinery_memory::{AchMatrix, Opened, Store, counted, open, take_notice};
use refinery_tools::ach::{AchArgs, By, ach_in, diagnostics, layout, totals_line};
use refinery_tui::cards::{body, dim, muted};
use refinery_tui::{
	FrontEnd,
	theme::{ACCENT_OK, ACCENT_WARN, TEXT_BODY, TEXT_MUTED},
};

/// How a rating is overridden from the panel.
const RATE_USAGE: &str = "`/ach rate <matrix> <evidence> <hypothesis> <score> [note]` overrides a rating — the \
	 matrix, the row, the column and the score are numbers, and a score is -2 (very \
	 consistent) to 2 (very inconsistent)";

/// `/ach` draws the latest matrix. `/ach rate <matrix> <evidence> <hypothesis> <score> [note]`
/// overrides a rating.
pub(super) async fn handle_ach_command(tui: &mut dyn FrontEnd, arg: &str) -> Result<()> {
	let store = match open().await {
		Opened::Ready(store) => store,
		Opened::Off(reason) => {
			let _ = take_notice();
			return off(tui, &reason);
		}
	};
	let arg = arg.trim();
	if arg.is_empty() {
		return show(tui, &store).await;
	}
	let mut words = arg.splitn(2, char::is_whitespace);
	let head = words.next().unwrap_or("");
	let Some(rest) = words.next() else {
		return tui.commit_error(&format!("`/ach` draws the latest matrix · {RATE_USAGE}"));
	};
	if head != "rate" {
		return tui.commit_error(&format!(
			"\"{head}\" is not an `/ach` command · {RATE_USAGE}"
		));
	}
	let mut fields = rest.splitn(4, char::is_whitespace);
	let (Some(matrix), Some(evidence), Some(hypothesis), Some(tail)) =
		(fields.next(), fields.next(), fields.next(), fields.next())
	else {
		return tui.commit_error(RATE_USAGE);
	};
	let (score, note) = match tail.split_once(char::is_whitespace) {
		Some((score, note)) => (score, note.trim()),
		None => (tail, ""),
	};
	let (Ok(matrix), Ok(evidence), Ok(hypothesis), Ok(score)) = (
		matrix.parse::<i64>(),
		evidence.parse::<i64>(),
		hypothesis.parse::<i64>(),
		score.parse::<i64>(),
	) else {
		return tui.commit_error(RATE_USAGE);
	};
	let args = AchArgs {
		action: "rate".to_string(),
		matrix: Some(matrix),
		evidence: Some(evidence),
		hypothesis: Some(hypothesis),
		score: Some(score),
		note: (!note.is_empty()).then(|| note.to_string()),
		..Default::default()
	};
	// The user's rating overrides the model's, and the tool says so in its answer.
	match ach_in(&args, By::User, Some(store)).await {
		Ok(said) => tui.commit_system_note(
			"ach",
			said.lines()
				.map(|line| Line::from(body(line.to_string())))
				.collect(),
		),
		Err(error) => tui.commit_error(&error.to_string()),
	}
}

/// The latest matrix as the panel draws it: the header, the grid with the leader's column bold,
/// the totals with the leader named in words, the diagnostics, and the sentence that keeps the
/// judgement honest. Colour is never the only sign: the leader is bold and named.
fn matrix_lines(matrix: &AchMatrix) -> Vec<Line<'static>> {
	let laid = layout(matrix);
	let mut lines = vec![Line::from(muted(format!(
		"ach #{} · \"{}\" · {} hypotheses · {} · {RATE_USAGE}",
		matrix.id,
		laid.question,
		matrix.hypotheses.len(),
		counted(matrix.evidence.len() as i64, "evidence row"),
	)))];
	let mut head = vec![Span::styled(" ".repeat(laid.width + 2), Style::default())];
	for (at, column) in laid.columns.iter().enumerate() {
		let style = if at == laid.leader {
			Style::default().fg(ACCENT_OK).add_modifier(Modifier::BOLD)
		} else {
			Style::default().fg(TEXT_MUTED)
		};
		head.push(Span::styled(
			format!("{:<cw$}  ", column, cw = laid.columns_width[at]),
			style,
		));
	}
	lines.push(Line::from(head));
	for (label, cells) in &laid.rows {
		let mut line = vec![dim(format!("{:<width$}  ", label, width = laid.width))];
		for (column, cell) in cells.iter().enumerate() {
			// A positive rating argues against the hypothesis, so it reads as a warning; a
			// negative one as evidence for it. The leader's column is bold above and below.
			let style = match cell.as_str() {
				"·" | "0" => Style::default().fg(TEXT_MUTED),
				cell if cell.starts_with('-') => Style::default().fg(ACCENT_OK),
				_ => Style::default().fg(ACCENT_WARN),
			};
			let style = if column == laid.leader {
				style.add_modifier(Modifier::BOLD)
			} else {
				style
			};
			line.push(Span::styled(
				format!("{:>cw$}  ", cell, cw = laid.columns_width[column]),
				style,
			));
		}
		lines.push(Line::from(line));
	}
	let mut totals = vec![dim(format!("{:<width$}  ", "total", width = laid.width))];
	for (at, total) in laid.totals.iter().enumerate() {
		let mut text = format!("{:>cw$}", total.to_string(), cw = laid.columns_width[at]);
		let style = if at == laid.leader {
			text.push_str(" ← leads");
			Style::default().fg(ACCENT_OK).add_modifier(Modifier::BOLD)
		} else {
			Style::default().fg(TEXT_BODY)
		};
		totals.push(Span::styled(text, style));
	}
	lines.push(Line::from(totals));
	let mut said = totals_line(&laid.totals, laid.leader, laid.tied);
	if matrix.evidence.is_empty() {
		said.push_str(" · no evidence yet");
	}
	lines.push(Line::from(body(said)));
	// The diagnostics read as findings; the judgement that closes them stands a shade dimmer.
	let diags = diagnostics(matrix, &matrix.cells());
	if let Some((footer, findings)) = diags.split_last() {
		for finding in findings {
			lines.push(Line::from(muted(finding.clone())));
		}
		lines.push(Line::from(dim(footer.clone())));
	}
	lines
}

/// The latest matrix, or how the first one is started.
async fn show(tui: &mut dyn FrontEnd, store: &Arc<Store>) -> Result<()> {
	let could_not = |what: &str, error: sqlx::Error| {
		refinery_base::Error::from(format!("the matrix could not be {what}: {error}"))
	};
	let Some(id) = store
		.ach_latest()
		.await
		.map_err(|error| could_not("read", error))?
	else {
		return tui.commit_system_note(
			"ach",
			vec![Line::from(dim(
				"no matrix is open yet; ask for the `ach` tool with action open — a question \
				 and two to eight hypotheses"
					.to_string(),
			))],
		);
	};
	let Some(matrix) = store
		.ach_matrix(id)
		.await
		.map_err(|error| could_not("read", error))?
	else {
		return tui.commit_error(&format!("there is no matrix #{id} here"));
	};
	tui.commit_system_note(&format!("ach · matrix #{id}"), matrix_lines(&matrix))
}

/// The file is off for this run, and this is why.
fn off(tui: &mut dyn FrontEnd, reason: &str) -> Result<()> {
	tui.commit_system_note("ach", vec![Line::from(dim(reason.to_string()))])
}

#[cfg(test)]
mod tests;
