//! `/ach`: the latest matrix, drawn with the numbers in its cells and the leader marked, and the
//! rating you can override.

use std::sync::Arc;

use ratatui::{
	style::{Modifier, Style},
	text::{Line, Span},
};

use crate::{
	Result,
	loop_v1::{
		memory::{AchMatrix, Opened, Store, counted, open, take_notice},
		tools::ach::{AchArgs, By, ach_in, diagnostics, layout, totals_line},
		tui::{
			InlineTui,
			theme::{ACCENT_OK, ACCENT_WARN, TEXT_BODY, TEXT_DIM, TEXT_MUTED},
		},
	},
};

/// How a rating is overridden from the panel.
const RATE_USAGE: &str = "`/ach rate <matrix> <evidence> <hypothesis> <score> [note]` overrides a rating — the \
	 matrix, the row, the column and the score are numbers, and a score is -2 (very \
	 consistent) to 2 (very inconsistent)";

/// `/ach` draws the latest matrix. `/ach rate <matrix> <evidence> <hypothesis> <score> [note]`
/// overrides a rating.
pub(super) async fn handle_ach_command(tui: &mut InlineTui, arg: &str) -> Result<()> {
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
				.map(|line| {
					Line::from(Span::styled(
						line.to_string(),
						Style::default().fg(TEXT_BODY),
					))
				})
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
	let mut lines = vec![Line::from(Span::styled(
		format!(
			"ach #{} · \"{}\" · {} hypotheses · {} · {RATE_USAGE}",
			matrix.id,
			laid.question,
			matrix.hypotheses.len(),
			counted(matrix.evidence.len() as i64, "evidence row"),
		),
		Style::default().fg(TEXT_MUTED),
	))];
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
		let mut line = vec![Span::styled(
			format!("{:<width$}  ", label, width = laid.width),
			Style::default().fg(TEXT_DIM),
		)];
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
	let mut totals = vec![Span::styled(
		format!("{:<width$}  ", "total", width = laid.width),
		Style::default().fg(TEXT_DIM),
	)];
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
	lines.push(Line::from(Span::styled(
		said,
		Style::default().fg(TEXT_BODY),
	)));
	// The diagnostics read as findings; the judgement that closes them stands a shade dimmer.
	let diags = diagnostics(matrix, &matrix.cells());
	if let Some((footer, findings)) = diags.split_last() {
		for finding in findings {
			lines.push(Line::from(Span::styled(
				finding.clone(),
				Style::default().fg(TEXT_MUTED),
			)));
		}
		lines.push(Line::from(Span::styled(
			footer.clone(),
			Style::default().fg(TEXT_DIM),
		)));
	}
	lines
}

/// The latest matrix, or how the first one is started.
async fn show(tui: &mut InlineTui, store: &Arc<Store>) -> Result<()> {
	let could_not = |what: &str, error: sqlx::Error| {
		crate::AnyError::from(format!("the matrix could not be {what}: {error}"))
	};
	let Some(id) = store
		.ach_latest()
		.await
		.map_err(|error| could_not("read", error))?
	else {
		return tui.commit_system_note(
			"ach",
			vec![Line::from(Span::styled(
				"no matrix is open yet; ask for the `ach` tool with action open — a question \
				 and two to eight hypotheses"
					.to_string(),
				Style::default().fg(TEXT_DIM),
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
fn off(tui: &mut InlineTui, reason: &str) -> Result<()> {
	tui.commit_system_note(
		"ach",
		vec![Line::from(Span::styled(
			reason.to_string(),
			Style::default().fg(TEXT_DIM),
		))],
	)
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::loop_v1::memory::{AchEvidence, AchHypothesis, AchRating};

	fn matrix() -> AchMatrix {
		AchMatrix {
			id: 4,
			question: "Is the exercise a prelude?".to_string(),
			opened_at: "2026-12-06T02:03:00Z".to_string(),
			hypotheses: vec![
				AchHypothesis {
					number: 1,
					text: "a drill".to_string(),
				},
				AchHypothesis {
					number: 2,
					text: "a probe".to_string(),
				},
				AchHypothesis {
					number: 3,
					text: "signalling".to_string(),
				},
			],
			evidence: vec![
				AchEvidence {
					number: 1,
					text: "two battalions at the railhead".to_string(),
					source_id: 12,
					source_title: Some("Rail movement".to_string()),
				},
				AchEvidence {
					number: 2,
					text: "leave cancelled".to_string(),
					source_id: 13,
					source_title: None,
				},
			],
			ratings: vec![
				AchRating {
					evidence: 1,
					hypothesis: 1,
					score: 2,
					note: String::new(),
					by: "model".to_string(),
				},
				AchRating {
					evidence: 1,
					hypothesis: 2,
					score: -2,
					note: String::new(),
					by: "model".to_string(),
				},
				AchRating {
					evidence: 2,
					hypothesis: 3,
					score: 1,
					note: String::new(),
					by: "user".to_string(),
				},
			],
		}
	}

	#[test]
	fn the_matrix_is_drawn_with_the_leader_marked_in_weight_and_in_words() {
		let lines = matrix_lines(&matrix());
		let drawn: Vec<String> = lines.iter().map(|line| line.to_string()).collect();
		let joined = drawn.join("\n");
		assert!(
			drawn[0].starts_with(
				"ach #4 · \"Is the exercise a prelude?\" · 3 hypotheses · 2 evidence rows · "
			),
			"{}",
			drawn[0]
		);
		assert!(drawn[0].contains("/ach rate"), "{}", drawn[0]);
		assert!(
			drawn[1].contains("H1 a drill") && drawn[1].contains("H3 signalling"),
			"{}",
			drawn[1]
		);
		let row = drawn
			.iter()
			.find(|line| line.starts_with("E2 [S13] leave cancelled"))
			.unwrap_or_else(|| panic!("the row is drawn:\n{joined}"));
		assert!(
			row.contains("the snapshot is no longer kept"),
			"a source that has left the file is said so: {row}"
		);
		assert!(row.trim_end().ends_with("+1"), "{row}");
		let total = drawn
			.iter()
			.find(|line| line.starts_with("total"))
			.unwrap_or_else(|| panic!("the totals are drawn:\n{joined}"));
		assert!(total.contains("← leads"), "the leader is marked: {total}");
		assert!(
			joined.contains(
				"inconsistency totals, the lowest first: H2 0 (leads) · H3 1 · H1 2"
			),
			"the leader is named in words:\n{joined}"
		);
		assert!(
			joined.contains("1 cell overridden by you (/ach rate)"),
			"\n{joined}"
		);
		assert!(
			joined.contains("no hypothesis is ever called true"),
			"\n{joined}"
		);
	}

	#[test]
	fn an_empty_matrix_is_a_header_and_how_to_start() {
		let mut empty = matrix();
		empty.evidence.clear();
		empty.ratings.clear();
		let joined = matrix_lines(&empty)
			.iter()
			.map(|line| line.to_string())
			.collect::<Vec<_>>()
			.join("\n");
		assert!(joined.contains("0 evidence rows"), "{joined}");
		assert!(joined.contains("no evidence yet"), "{joined}");
	}
}
