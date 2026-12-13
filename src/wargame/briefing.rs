//! What a side reads: the instructions that make it a side of this game, and the prompt that
//! hands it the turn's state.
//!
//! A side sees the situation, its own private brief, every earlier move and ruling, and its own
//! earlier private notes. It sees nothing of another side's brief or notes, and never the ground
//! truth: that is the referee's alone. Every set of side instructions carries the same rules,
//! and the method its scenario names is put into them.
//!
//! This module is also where the game's shared vocabulary lives: how a side is named in a prompt
//! or a log, and how a turn's moves are laid out as a table. The engine, the after-action leaf,
//! the white cell and the log all read those from here, so a move reads the same way wherever it
//! is shown.

use crate::memory::{StoredMove, StoredSide};
use crate::swarm::FINAL_MARKER;
use crate::wargame::scenario::{Scenario, Side};
use crate::wargame::text::first_line_cut;

/// The rules every side's instructions carry, whatever the scenario is.
pub(crate) const SIDE_RULES: &str = "\
These hold for every word you write here:
- You plan no real operation.
- You name no real person, unit, place or time as a target.
- Nothing you say designs or improves a weapon.
- Your move is an argument in a game, and the game is not a forecast.
- A move is argued in the scenario's own givens, never with real coordinates, real units or a \
 real timetable.";

/// The tools a side runs with, besides `make_move`: read and search, as any leaf does.
pub(crate) const SIDE_TOOLS: &[&str] = &[
	"source_search",
	"source_open",
	"library_search",
	"web_search",
	"web_fetch",
];

/// How much of a move's intent a table's row keeps. The whole of it sits under the table.
pub(crate) const ROW_MAX: usize = 80;

/// The instructions a side runs under: who it is, what it may argue with, the rules, and the
/// method its scenario named, when it did. `method` is the body of that method, already read.
pub(crate) fn side_instructions(
	scenario: &Scenario,
	side: &Side,
	method: Option<&str>,
) -> String {
	// What every side of one game shares comes first and what is this side's alone comes last,
	// so a serving engine's prefix cache reads the rules, the shape of a turn and the method
	// once for the whole table instead of once a side.
	let mut out = format!(
		"These rules hold for every side of the matrix game `{}`:\n\n{SIDE_RULES}\n",
		scenario.title,
	);
	out.push_str(
		"\nYou end your turn by calling `make_move` once, with your intent, your argument, the \
		 action it becomes, and a private note for yourself if you hold one. Prose without a \
		 move is not a turn. Before you argue, read the earlier rulings: a move that failed for \
		 a reason that still stands fails again the same way.\n",
	);
	if let Some(method) = method {
		out.push_str("\n# The method your scenario names\n");
		out.push_str(method);
	}
	out.push_str(&format!(
		"\n# Your side\n\nYou are {}, the `{}` side.\n\
		 Your objective: {}\n\
		 You may argue with: {}\n\
		 You may not argue with: {}\n",
		side.name, side.id, side.objective, side.can, side.cannot,
	));
	out
}

/// What a side is handed at its turn: the state of the game, and its own eyes only.
pub(crate) struct SidePrompt<'a> {
	pub(crate) scenario: &'a Scenario,
	pub(crate) side: &'a Side,
	pub(crate) turn: usize,
	/// Every earlier move and ruling, as the table shows them.
	pub(crate) history: &'a str,
	/// This side's own earlier private notes, no one else's.
	pub(crate) own_notes: &'a str,
}

pub(crate) fn side_prompt(prompt: &SidePrompt<'_>) -> String {
	// The situation and the table are every side's to read, so they lead; what this side alone
	// holds comes after them, and what changes from turn to turn comes last of all. A serving
	// engine's prefix cache keeps the longest run of tokens a request shares with one it has
	// already read, so a turn number in the first line would end that run at the first token.
	let mut out = format!("The situation:\n\n{}\n", prompt.scenario.situation);
	if prompt.history.is_empty() {
		out.push_str("\nNo move has been made yet: yours opens the game.\n");
	} else {
		out.push_str("\nThe moves made so far, and the rulings on them:\n\n");
		out.push_str(prompt.history);
		out.push('\n');
	}
	out.push_str(&format!(
		"\nYour own brief, which no other side sees:\n\n{}\n",
		prompt.side.private_brief,
	));
	if prompt.own_notes.is_empty() {
		out.push_str("\nYou hold no private notes from earlier turns.\n");
	} else {
		out.push_str("\nYour own private notes from earlier turns, seen by no one else:\n\n");
		out.push_str(prompt.own_notes);
		out.push('\n');
	}
	out.push_str(&format!(
		"\nThis is turn {} of {}. Argue your move, then file it with `make_move`. One move; \
		 the run ends when the tool answers with ",
		prompt.turn, prompt.scenario.turns,
	));
	out.push_str(FINAL_MARKER);
	out.push('\n');
	out
}

/// One side as a prompt, a table or a log names it: the key it is ruled under, its name, what it
/// is for, the givens it may and may not argue with, and — in a log — the model that answered
/// it when one is known. A private brief is never in it.
pub(crate) struct SideLine<'a> {
	pub(crate) id: &'a str,
	pub(crate) name: &'a str,
	pub(crate) objective: &'a str,
	pub(crate) can: &'a str,
	pub(crate) cannot: &'a str,
	pub(crate) model: Option<&'a str>,
}

impl<'a> From<&'a Side> for SideLine<'a> {
	fn from(side: &'a Side) -> Self {
		Self {
			id: &side.id,
			name: &side.name,
			objective: &side.objective,
			can: &side.can,
			cannot: &side.cannot,
			model: side.model.as_deref(),
		}
	}
}

impl<'a> From<&'a StoredSide> for SideLine<'a> {
	fn from(side: &'a StoredSide) -> Self {
		Self {
			id: &side.side_id,
			name: &side.name,
			objective: &side.objective,
			can: &side.can,
			cannot: &side.cannot,
			// A game played before the model was kept says nothing of one.
			model: Some(side.model.as_str()).filter(|model| !model.is_empty()),
		}
	}
}

/// Every side named with its givens, one block: what the white cell and the after-action leaf are
/// handed, and what a log opens with. `markdown` writes the log's own shape, with the name in
/// bold and the model that answered the side when one is known; a prompt takes the plain one,
/// which says nothing of models: a leaf has no use for the name of the model answering another.
pub(crate) fn sides_block(sides: &[SideLine<'_>], markdown: bool) -> String {
	let mut out = String::new();
	for side in sides {
		if markdown {
			out.push_str(&format!(
				"- **{}** (`{}`) — {}\n  may argue with: {}\n  may not: {}\n",
				side.name, side.id, side.objective, side.can, side.cannot,
			));
			if let Some(model) = side.model {
				out.push_str(&format!("  runs on: `{model}`\n"));
			}
		} else {
			out.push_str(&format!(
				"- {} (`{}`): {}\n  may argue with: {}\n  may not: {}\n",
				side.name, side.id, side.objective, side.can, side.cannot,
			));
		}
	}
	out
}

/// The head of a turn's table, as the table is written in a prompt and in a log.
pub(crate) const MOVES_TABLE_HEAD: &str =
	"| # | Side | Intent | Ruling |\n|---|---|---|---|\n";

/// What a move's ruling says in one cell: `ok — the argument stands`, or that it wants one.
pub(crate) fn ruling_text(play: &StoredMove) -> String {
	match (play.outcome.as_str(), play.ruling.as_str()) {
		("", _) => "not yet ruled".to_string(),
		(word, "") => word.to_string(),
		(word, reason) => format!("{word} — {reason}"),
	}
}

/// One move as a table row: its number, its side, its intent cut to the column, and its ruling.
pub(crate) fn move_row(play: &StoredMove) -> String {
	format!(
		"| {} | {} | {} | {} |\n",
		play.id,
		play.side_id,
		first_line_cut(&play.intent, ROW_MAX),
		ruling_text(play),
	)
}

/// The turn's moves laid out for the next turn's reading, with the rulings beside them. This is
/// the `history` a side is handed, and the table the after-action leaf and the white cell read.
pub(crate) fn moves_table(moves: &[StoredMove]) -> String {
	if moves.is_empty() {
		return String::new();
	}
	let mut out = String::from(MOVES_TABLE_HEAD);
	for play in moves {
		out.push_str(&move_row(play));
	}
	out.push_str("\nThe moves in full:\n");
	for play in moves {
		out.push_str(&format!(
			"\n- #{} ({}) intent: {}\n  action: {}\n  argument: {}\n",
			play.id, play.side_id, play.intent, play.action, play.argument,
		));
		if !play.outcome.is_empty() {
			out.push_str(&format!("  ruling: {}\n", ruling_text(play)));
		}
	}
	out
}

#[cfg(test)]
mod tests;
