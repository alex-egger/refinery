//! What a wargame puts in the transcript: the turn's moves as a real table, the ask for a
//! ruling, and the lines that open and close a game. The loop and the `/game` command draw
//! through these functions, so a test can pin every line a user reads.

use ratatui::{
	style::{Modifier, Style},
	text::{Line, Span},
};

use crate::loop_v1::{
	memory::{RulingWord, StoredMove},
	tui::theme::{ACCENT_ERR, ACCENT_OK, ACCENT_WARN, BRAND_CYAN, TEXT_BODY, TEXT_MUTED},
};

/// The most characters of an intent or an argument in the table's row. The whole of it sits in
/// the log; the row keeps the shape of the table.
const CELL_MAX: usize = 48;

/// The sentence the composer's hint line carries while a table wants a ruling. It says the same
/// thing the table's ask does, and it stands until every move is ruled.
pub(crate) fn ruling_hint(unruled: usize) -> String {
	format!("awaiting your ruling ({unruled} left): `<n> ok|part|fail - reason`, one a line")
}

/// The ask under the table: which moves want a ruling, and what a ruling line looks like.
pub(crate) fn ruling_ask(unruled: &[i64]) -> Line<'static> {
	let named = match unruled.len() {
		0 => "none".to_string(),
		1 => format!("#{}", unruled[0]),
		2 => format!("#{} and #{}", unruled[0], unruled[1]),
		_ => {
			let head: Vec<String> = unruled[..unruled.len() - 1]
				.iter()
				.map(|id| format!("#{id}"))
				.collect();
			format!("{} and #{}", head.join(", "), unruled[unruled.len() - 1])
		}
	};
	Line::from(Span::styled(
		format!("you are the referee: rule {named} — `<n> ok|part|fail - reason`, one a line"),
		Style::default().fg(ACCENT_WARN),
	))
}

/// The line a game opens with: which game, its sides by name, how many turns it runs.
pub(crate) fn started_lines(
	title: &str,
	sides: &[String],
	turns: usize,
) -> Vec<Line<'static>> {
	vec![Line::from(vec![
		Span::styled("the game is on: ", Style::default().fg(TEXT_MUTED)),
		Span::styled(
			format!("\"{title}\""),
			Style::default().fg(TEXT_BODY).add_modifier(Modifier::BOLD),
		),
		Span::styled(
			format!(
				" — {} · {turns} turn{}",
				sides.join(" vs "),
				if turns == 1 { "" } else { "s" },
			),
			Style::default().fg(TEXT_BODY),
		),
	])]
}

/// A turn's moves as a table in the house style: a move's number, its side, its intent and its
/// argument, and its ruling with the reason beside it. A move still waiting says so, and a side
/// that filed no move this turn is named under the table. Colour never carries the word alone:
/// `ok`, `part` and `fail` are written out.
pub(crate) fn moves_lines(
	turn: usize,
	moves: &[StoredMove],
	notes: &[String],
) -> Vec<Line<'static>> {
	let mut lines = vec![Line::from(Span::styled(
		format!(
			"turn {turn} · {} · ruled by you",
			if moves.is_empty() {
				"no move was filed".to_string()
			} else {
				format!(
					"{} move{}",
					moves.len(),
					if moves.len() == 1 { "" } else { "s" }
				)
			},
		),
		Style::default().fg(TEXT_MUTED),
	))];
	if moves.is_empty() {
		return lines;
	}
	let heads = ["#", "side", "intent", "argument", "ruling"];
	let numbers: Vec<String> = moves.iter().map(|play| play.id.to_string()).collect();
	let intents: Vec<String> = moves.iter().map(|play| cut(&play.intent)).collect();
	let arguments: Vec<String> = moves.iter().map(|play| cut(&play.argument)).collect();
	let rulings: Vec<String> = moves.iter().map(ruling_cell).collect();
	let widths = [
		heads[0].len().max(
			numbers
				.iter()
				.map(|cell| cell.chars().count())
				.max()
				.unwrap_or(1),
		),
		heads[1].len().max(
			moves
				.iter()
				.map(|play| play.side_id.chars().count())
				.max()
				.unwrap_or(4),
		),
		heads[2].len().max(
			intents
				.iter()
				.map(|cell| cell.chars().count())
				.max()
				.unwrap_or(6),
		),
		heads[3].len().max(
			arguments
				.iter()
				.map(|cell| cell.chars().count())
				.max()
				.unwrap_or(8),
		),
		heads[4].len().max(
			rulings
				.iter()
				.map(|cell| cell.chars().count())
				.max()
				.unwrap_or(6),
		),
	];
	let mut row = vec![Span::raw(" ")];
	for (at, head) in heads.iter().enumerate() {
		row.push(Span::styled(
			format!("{:<w$}  ", head, w = widths[at]),
			Style::default().fg(TEXT_MUTED),
		));
	}
	lines.push(Line::from(row));
	for (at, play) in moves.iter().enumerate() {
		let mut row = vec![
			Span::styled(
				format!("{:<w$}  ", numbers[at], w = widths[0]),
				Style::default().fg(BRAND_CYAN),
			),
			Span::styled(
				format!("{:<w$}  ", play.side_id, w = widths[1]),
				Style::default().fg(TEXT_BODY),
			),
			Span::styled(
				format!("{:<w$}  ", intents[at], w = widths[2]),
				Style::default().fg(TEXT_BODY),
			),
			Span::styled(
				format!("{:<w$}  ", arguments[at], w = widths[3]),
				Style::default().fg(TEXT_BODY),
			),
		];
		match ruling_parts(play) {
			// The word holds its column; the reason follows outside it, a shade dimmer.
			Some((word, style)) => {
				row.push(Span::styled(
					format!("{:<w$}  ", word, w = widths[4]),
					style,
				));
				if !play.ruling.is_empty() {
					row.push(Span::styled(
						play.ruling.clone(),
						Style::default().fg(TEXT_MUTED),
					));
				}
			}
			None => row.push(Span::styled(
				format!("{:<w$}  ", rulings[at], w = widths[4]),
				Style::default().fg(ACCENT_WARN),
			)),
		}
		lines.push(Line::from(row));
	}
	for note in notes {
		lines.push(Line::from(Span::styled(
			note.clone(),
			Style::default().fg(ACCENT_WARN),
		)));
	}
	lines
}

/// The word a move's ruling carries and the colour it reads in; `None` while it waits.
fn ruling_parts(play: &StoredMove) -> Option<(&'static str, Style)> {
	let (word, style) = match RulingWord::parse(&play.outcome)? {
		RulingWord::Ok => ("ok", Style::default().fg(ACCENT_OK)),
		RulingWord::Part => ("part", Style::default().fg(ACCENT_WARN)),
		RulingWord::Fail => ("fail", Style::default().fg(ACCENT_ERR)),
	};
	Some((word, style))
}

/// The table's ruling cell for one move: the word, or what waiting says.
fn ruling_cell(play: &StoredMove) -> String {
	if play.outcome.is_empty() {
		"wants a ruling".to_string()
	} else {
		play.outcome.clone()
	}
}

/// The lines a game closes with: why it stopped, what it played, what it cost, where the log
/// went, and how many of its indicators became watches.
pub(crate) fn finished_lines(
	reason: &str,
	note: &str,
	turns_played: usize,
	cost_usd: f64,
	written_to: Option<&std::path::Path>,
	watches: usize,
) -> Vec<Line<'static>> {
	let mut lines = vec![Line::from(vec![
		Span::styled("the game is over: ", Style::default().fg(TEXT_MUTED)),
		Span::styled(
			format!(
				"{reason} · {turns_played} turn{} played · ${cost_usd:.4} spent",
				if turns_played == 1 { "" } else { "s" },
			),
			Style::default().fg(TEXT_BODY),
		),
	])];
	if !note.is_empty() {
		lines.push(Line::from(Span::styled(
			note.to_string(),
			Style::default().fg(ACCENT_WARN),
		)));
	}
	lines.push(Line::from(Span::styled(
		match written_to {
			Some(path) => format!("the log is written to {}", path.display()),
			None => "no log was written: the memory file did not keep this game".to_string(),
		},
		Style::default().fg(TEXT_MUTED),
	)));
	lines.push(Line::from(Span::styled(
		if watches == 1 {
			"1 indicator became a watch; `/watch` lists it".to_string()
		} else if watches > 1 {
			format!("{watches} indicators became watches; `/watch` lists them")
		} else {
			"no indicator of this game became a watch".to_string()
		},
		Style::default().fg(TEXT_BODY),
	)));
	lines
}

/// The first sentence of a move's piece, cut where the table's column ends.
fn cut(text: &str) -> String {
	let line = text.lines().next().unwrap_or("").trim();
	let mut cut: String = line.chars().take(CELL_MAX).collect();
	if line.chars().count() > CELL_MAX {
		cut.push('…');
	}
	cut
}

#[cfg(test)]
mod tests {
	use super::*;

	fn play(
		id: i64,
		side: &str,
		intent: &str,
		argument: &str,
		outcome: &str,
		ruling: &str,
	) -> StoredMove {
		StoredMove {
			id,
			turn: 1,
			side_id: side.into(),
			intent: intent.into(),
			argument: argument.into(),
			action: "something filmed".into(),
			outcome: outcome.into(),
			ruling: ruling.into(),
		}
	}

	fn drawn(lines: &[Line<'static>]) -> Vec<String> {
		lines.iter().map(|line| line.to_string()).collect()
	}

	#[test]
	fn a_table_draws_a_row_a_move_with_its_ruling_in_its_colour() {
		let moves = vec![
			play(
				1,
				"blue",
				"Hold the flight.",
				"The givens give four hours.",
				"ok",
				"stands on the givens",
			),
			play(
				2,
				"red",
				"Sweep the strait.",
				"The watchers start at first light.",
				"part",
				"half the watchers",
			),
			play(
				3,
				"red",
				"Strike the airfield.",
				"The guns reach it.",
				"fail",
				"no strikes ashore",
			),
			play(4, "blue", "Fuel at sea.", "The tanker is there.", "", ""),
		];
		let lines = drawn(&moves_lines(1, &moves, &[]));
		assert!(
			lines[0].starts_with("turn 1 · 4 moves · ruled by you"),
			"{}",
			lines[0]
		);
		let head = &lines[1];
		for word in ["#", "side", "intent", "argument", "ruling"] {
			assert!(head.contains(word), "{head}");
		}
		let first = &lines[2];
		assert!(
			!first.contains('|'),
			"the table is aligned text, not markdown: {first}"
		);
		assert!(first.contains("1") && first.contains("blue"), "{first}");
		assert!(first.contains("Hold the flight."), "{first}");
		assert!(first.contains("ok"), "{first}");
		assert!(first.contains("stands on the givens"), "{first}");
		let waiting = lines
			.iter()
			.find(|line| line.contains("Fuel at sea."))
			.unwrap_or_else(|| panic!("the unruled move is drawn: {lines:?}"));
		assert!(waiting.contains("wants a ruling"), "{waiting}");
		let failed = lines
			.iter()
			.find(|line| line.contains("Strike the airfield."))
			.unwrap_or_else(|| panic!("the failed move is drawn: {lines:?}"));
		assert!(failed.contains("fail"), "{failed}");
		assert!(failed.contains("no strikes ashore"), "{failed}");
	}

	#[test]
	fn an_unruled_table_asks_and_names_its_moves() {
		let moves = vec![play(7, "blue", "Hold.", "The givens.", "", "")];
		let mut lines = drawn(&moves_lines(
			2,
			&moves,
			&["`red` did not move this turn: the run ended without a move".into()],
		));
		lines.push(ruling_ask(&[7]).to_string());
		let ask = lines.last().unwrap();
		assert!(ask.contains("you are the referee"), "{ask}");
		assert!(ask.contains("#7"), "{ask}");
		assert!(ask.contains("`<n> ok|part|fail - reason`"), "{ask}");
		assert!(
			lines[0].contains("1 move"),
			"one move is said so: {}",
			lines[0]
		);
		assert!(
			lines
				.iter()
				.any(|line| line.contains("did not move this turn")),
			"a silent side is named: {lines:?}"
		);
	}

	#[test]
	fn the_hint_says_what_a_ruling_line_looks_like_and_what_is_left() {
		assert_eq!(
			ruling_hint(2),
			"awaiting your ruling (2 left): `<n> ok|part|fail - reason`, one a line"
		);
		assert!(ruling_hint(1).contains("(1 left)"), "{}", ruling_hint(1));
	}

	#[test]
	fn a_game_opens_with_its_name_its_sides_and_its_turns() {
		let lines = drawn(&started_lines(
			"The Test Strait",
			&["Bluefleet".into(), "Redmar".into()],
			2,
		));
		assert_eq!(lines.len(), 1);
		assert!(
			lines[0].contains(
				"the game is on: \"The Test Strait\" — Bluefleet vs Redmar · 2 turns"
			),
			"{}",
			lines[0]
		);
	}

	#[test]
	fn a_game_closes_with_why_what_where_and_what_to_watch() {
		// The path is shown as this platform writes it, and the line is read the same way.
		let log = std::path::Path::new("/work/wargames/strait-2026-12-06.md");
		let lines = drawn(&finished_lines("played out", "", 2, 0.4, Some(log), 2));
		assert!(
			lines[0].contains("the game is over: played out · 2 turns played · $0.4000 spent"),
			"{}",
			lines[0]
		);
		assert!(
			lines[1].contains(&format!("the log is written to {}", log.display())),
			"{}",
			lines[1]
		);
		assert!(
			lines[2].contains("2 indicators became watches"),
			"{}",
			lines[2]
		);
		assert!(lines[2].contains("/watch"), "{}", lines[2]);
		let bare = drawn(&finished_lines("played out", "", 1, 0.0, None, 0));
		assert!(bare[0].contains("1 turn played"), "{}", bare[0]);
		assert!(bare[1].contains("no log was written"), "{}", bare[1]);
		assert!(bare[2].contains("no indicator"), "{}", bare[2]);
	}

	#[test]
	fn a_failed_after_action_is_said_under_the_close() {
		let lines = drawn(&finished_lines(
			"played out",
			"the after-action leaf did not run: no analysis was written",
			1,
			0.1,
			None,
			0,
		));
		assert!(
			lines[1].contains("the after-action leaf did not run"),
			"{}",
			lines[1]
		);
	}
}
