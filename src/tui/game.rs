//! What a wargame puts in the transcript: the turn's moves as a real table, the ask for a
//! ruling, and the lines that open and close a game. The loop and the `/game` command draw
//! through these functions, so a test can pin every line a user reads.

use ratatui::{
	style::Style,
	text::{Line, Span},
};

use crate::tui::cards::{accent, body, body_bold, muted, warn};
use crate::{
	memory::{RulingWord, StoredMove},
	tui::theme::{ACCENT_ERR, ACCENT_OK, ACCENT_WARN, BRAND_CYAN, TEXT_MUTED},
	wargame::engine::Spend,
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
	Line::from(warn(format!(
		"you are the referee: rule {named} — `<n> ok|part|fail - reason`, one a line"
	)))
}

/// The line a game opens with: which game, its sides by name, how many turns it runs.
pub(crate) fn started_lines(
	title: &str,
	sides: &[String],
	turns: usize,
) -> Vec<Line<'static>> {
	vec![Line::from(vec![
		muted("the game is on: "),
		body_bold(format!("\"{title}\"")),
		body(format!(
			" — {} · {turns} turn{}",
			sides.join(" vs "),
			if turns == 1 { "" } else { "s" },
		)),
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
	let mut lines = vec![Line::from(muted(format!(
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
	)))];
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
		row.push(muted(format!("{:<w$}  ", head, w = widths[at])));
	}
	lines.push(Line::from(row));
	for (at, play) in moves.iter().enumerate() {
		let mut row = vec![
			accent(format!("{:<w$}  ", numbers[at], w = widths[0])),
			body(format!("{:<w$}  ", play.side_id, w = widths[1])),
			body(format!("{:<w$}  ", intents[at], w = widths[2])),
			body(format!("{:<w$}  ", arguments[at], w = widths[3])),
		];
		match ruling_parts(play) {
			// The word holds its column; the reason follows outside it, a shade dimmer.
			Some((word, style)) => {
				row.push(Span::styled(
					format!("{:<w$}  ", word, w = widths[4]),
					style,
				));
				if !play.ruling.is_empty() {
					row.push(muted(play.ruling.clone()));
				}
			}
			None => row.push(warn(format!("{:<w$}  ", rulings[at], w = widths[4]))),
		}
		lines.push(Line::from(row));
	}
	for note in notes {
		lines.push(Line::from(warn(note.clone())));
	}
	lines
}

/// The word a move's ruling carries and the colour it reads in; `None` while it waits.
fn ruling_parts(play: &StoredMove) -> Option<(&'static str, Style)> {
	Some(word_style(RulingWord::parse(&play.outcome)?))
}

/// The word a ruling reads in, and the colour it takes. Colour never carries the word alone:
/// `ok`, `part` and `fail` are written out.
fn word_style(word: RulingWord) -> (&'static str, Style) {
	match word {
		RulingWord::Ok => ("ok", Style::default().fg(ACCENT_OK)),
		RulingWord::Part => ("part", Style::default().fg(ACCENT_WARN)),
		RulingWord::Fail => ("fail", Style::default().fg(ACCENT_ERR)),
	}
}

/// The line a ruling lands on: the move's number, the word and its reason, and what the table
/// still wants. Drawn as each word lands, so a referee watches the table fill in rather than
/// waiting for the whole of it.
pub(crate) fn ruling_taken_line(
	move_id: i64,
	word: RulingWord,
	reason: &str,
	left: usize,
) -> Line<'static> {
	let (label, style) = word_style(word);
	let tail = match left {
		0 => "the table is whole".to_string(),
		1 => "1 move still wants a ruling".to_string(),
		_ => format!("{left} moves still want a ruling"),
	};
	let said = if reason.is_empty() {
		"no reason given"
	} else {
		reason
	};
	Line::from(vec![
		Span::styled(format!("#{move_id} "), Style::default().fg(BRAND_CYAN)),
		Span::styled(format!("{label} "), style),
		Span::styled(
			format!("— {said} · {tail}"),
			Style::default().fg(TEXT_MUTED),
		),
	])
}

/// The table's ruling cell for one move: the word, or what waiting says.
fn ruling_cell(play: &StoredMove) -> String {
	if play.outcome.is_empty() {
		"wants a ruling".to_string()
	} else {
		play.outcome.clone()
	}
}

/// The lines a game closes with: why it stopped, what it played, what it cost and read,
/// where the log went, and how many of its indicators became watches.
pub(crate) fn finished_lines(
	reason: &str,
	note: &str,
	turns_played: usize,
	spend: Spend,
	written_to: Option<&std::path::Path>,
	watches: usize,
) -> Vec<Line<'static>> {
	let mut lines = vec![Line::from(vec![
		muted("the game is over: "),
		body(format!(
			"{reason} · {turns_played} turn{} played · ${:.4} spent · {}",
			if turns_played == 1 { "" } else { "s" },
			spend.cost_usd,
			token_words(spend.tokens, spend.cached_tokens),
		)),
	])];
	if !note.is_empty() {
		lines.push(Line::from(warn(note.to_string())));
	}
	lines.push(Line::from(muted(match written_to {
		Some(path) => format!("the log is written to {}", path.display()),
		None => "no log was written: the memory file did not keep this game".to_string(),
	})));
	lines.push(Line::from(body(if watches == 1 {
		"1 indicator became a watch; `/watch` lists it".to_string()
	} else if watches > 1 {
		format!("{watches} indicators became watches; `/watch` lists them")
	} else {
		"no indicator of this game became a watch".to_string()
	})));
	lines
}

/// What a game read and wrote, in the words its close line carries: the tokens, and how many
/// of them the provider's prompt cache served when it served any.
fn token_words(tokens: u64, cached: u64) -> String {
	if cached == 0 {
		format!("{tokens} tokens")
	} else {
		format!("{tokens} tokens ({cached} cached)")
	}
}

/// The first sentence of a move's piece, cut where the table's column ends.
fn cut(text: &str) -> String {
	crate::wargame::text::first_line_cut(text, CELL_MAX)
}

#[cfg(test)]
mod tests;
