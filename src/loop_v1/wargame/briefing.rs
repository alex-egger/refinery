//! What a side reads: the instructions that make it a side of this game, and the prompt that
//! hands it the turn's state.
//!
//! A side sees the situation, its own private brief, every earlier move and ruling, and its own
//! earlier private notes. It sees nothing of another side's brief or notes, and never the ground
//! truth: that is the referee's alone. Every set of side instructions carries the same rules,
//! and the method its scenario names is put into them.

use crate::loop_v1::memory::StoredMove;
use crate::loop_v1::swarm::FINAL_MARKER;
use crate::loop_v1::wargame::scenario::{Scenario, Side};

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

/// The instructions a side runs under: who it is, what it may argue with, the rules, and the
/// method its scenario named, when it did. `method` is the body of that method, already read.
pub(crate) fn side_instructions(
	scenario: &Scenario,
	side: &Side,
	method: Option<&str>,
) -> String {
	let mut out = format!(
		"You are {}, the `{}` side of the matrix game `{}`.\n\n\
		 Your objective: {}\n\
		 You may argue with: {}\n\
		 You may not argue with: {}\n\n\
		 {SIDE_RULES}\n",
		side.name, side.id, scenario.title, side.objective, side.can, side.cannot,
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
	let mut out = format!(
		"Turn {} of {}. The situation:\n\n{}\n\n\
		 Your own brief, which no other side sees:\n\n{}\n",
		prompt.turn,
		prompt.scenario.turns,
		prompt.scenario.situation,
		prompt.side.private_brief,
	);
	if prompt.history.is_empty() {
		out.push_str("\nNo move has been made yet: yours opens the game.\n");
	} else {
		out.push_str("\nThe moves made so far, and the rulings on them:\n\n");
		out.push_str(prompt.history);
		out.push('\n');
	}
	if prompt.own_notes.is_empty() {
		out.push_str("\nYou hold no private notes from earlier turns.\n");
	} else {
		out.push_str("\nYour own private notes from earlier turns, seen by no one else:\n\n");
		out.push_str(prompt.own_notes);
		out.push('\n');
	}
	out.push_str(
		"\nArgue your move, then file it with `make_move`. One move; the run ends when the tool \
		 answers with ",
	);
	out.push_str(FINAL_MARKER);
	out.push('\n');
	out
}

/// The turn's moves laid out for the next turn's reading, with the rulings beside them. This is
/// the `history` a side is handed, and the table the log renders a turn of.
pub(crate) fn moves_table(moves: &[StoredMove]) -> String {
	if moves.is_empty() {
		return String::new();
	}
	let mut out = String::from("| # | Side | Intent | Ruling |\n|---|---|---|---|\n");
	for play in moves {
		out.push_str(&format!(
			"| {} | {} | {} | {} |\n",
			play.id,
			play.side_id,
			one_line(&play.intent),
			ruling_word(play),
		));
	}
	out.push_str("\nThe moves in full:\n");
	for play in moves {
		out.push_str(&format!(
			"\n- #{} ({}) intent: {}\n  action: {}\n  argument: {}\n",
			play.id, play.side_id, play.intent, play.action, play.argument,
		));
		if let Some(ruling) = ruled_line(play) {
			out.push_str(&format!("  ruling: {ruling}\n"));
		}
	}
	out
}

/// `ok — the argument stands`, or `—` for a move the referee has not ruled yet.
fn ruling_word(play: &StoredMove) -> String {
	ruled_line(play).unwrap_or_else(|| "not yet ruled".to_string())
}

fn ruled_line(play: &StoredMove) -> Option<String> {
	match (play.outcome.as_str(), play.ruling.as_str()) {
		("", _) => None,
		(word, "") => Some(word.to_string()),
		(word, reason) => Some(format!("{word} — {reason}")),
	}
}

/// The first sentence of a piece of a move, for the table's row. Long text is cut, the whole of
/// it sits under the table.
fn one_line(text: &str) -> String {
	let line = text.lines().next().unwrap_or("").trim();
	let mut cut: String = line.chars().take(80).collect();
	if line.chars().count() > 80 {
		cut.push('…');
	}
	cut
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::loop_v1::wargame::scenario::parse;

	fn scenario() -> Scenario {
		parse(
			"title = \"The Test Strait\"\nturns = 2\nsituation = \"A strait and a convoy.\"\
			 \nground_truth = \"The referee knows the batteries are short.\"\n\
			 [sides.blue]\nname = \"Bluefleet\"\nobjective = \"Move the convoy.\"\ncan = \"Six escorts.\"\
			 \ncannot = \"No strikes ashore.\"\nprivate = \"Your aircraft are short on hours.\"\n\
			 [sides.red]\nname = \"Redmar\"\nobjective = \"Stop the convoy.\"\ncan = \"Shore guns.\"\
			 \ncannot = \"No mines.\"\nprivate = \"You know the convoy sails at dawn.\"\n",
		)
		.expect("a valid scenario")
	}

	#[test]
	fn a_side_sees_its_own_brief_and_no_other_side_s_and_never_the_truth() {
		let scenario = scenario();
		let blue = &scenario.sides[0];
		let prompt = side_prompt(&SidePrompt {
			scenario: &scenario,
			side: blue,
			turn: 1,
			history: "",
			own_notes: "",
		});
		assert!(
			prompt.contains("Your aircraft are short on hours."),
			"{prompt}"
		);
		assert!(
			!prompt.contains("You know the convoy sails at dawn."),
			"{prompt}"
		);
		assert!(
			!prompt.contains("the batteries are short"),
			"the ground truth never reaches a side: {prompt}"
		);
		assert!(prompt.contains("A strait and a convoy."), "{prompt}");
		assert!(prompt.contains("make_move"), "{prompt}");
	}

	#[test]
	fn the_instructions_carry_the_rules_the_side_block_and_the_method() {
		let scenario = scenario();
		let red = &scenario.sides[1];
		let instructions =
			side_instructions(&scenario, red, Some("\nThe method's body, in full.\n"));
		assert!(instructions.contains(SIDE_RULES), "{instructions}");
		assert!(instructions.contains("Stop the convoy."), "{instructions}");
		assert!(instructions.contains("No mines."), "{instructions}");
		assert!(
			instructions.contains("The method's body, in full."),
			"{instructions}"
		);
		let bare = side_instructions(&scenario, red, None);
		assert!(!bare.contains("method"), "{bare}");
	}

	#[test]
	fn a_side_is_handed_the_history_and_its_own_notes_alone() {
		let scenario = scenario();
		let blue = &scenario.sides[0];
		let history = moves_table(&[StoredMove {
			id: 7,
			turn: 1,
			side_id: "blue".into(),
			intent: "Hold the aircraft over the convoy.".into(),
			argument: "The givens give four hours of station time.".into(),
			action: "The flight launches early.".into(),
			outcome: "ok".into(),
			ruling: "the argument stands".into(),
		}]);
		let prompt = side_prompt(&SidePrompt {
			scenario: &scenario,
			side: blue,
			turn: 2,
			history: &history,
			own_notes: "turn 1: the flight needs a spare crew.",
		});
		assert!(prompt.contains("#7"), "{prompt}");
		assert!(prompt.contains("ok — the argument stands"), "{prompt}");
		assert!(prompt.contains("the flight needs a spare crew"), "{prompt}");
		assert!(!prompt.contains("kept out of the table"), "{prompt}");
	}

	#[test]
	fn an_unruled_move_says_so_in_the_table() {
		let table = moves_table(&[StoredMove {
			id: 9,
			turn: 1,
			side_id: "red".into(),
			intent: "Shoot.".into(),
			argument: "a".into(),
			action: "b".into(),
			outcome: String::new(),
			ruling: String::new(),
		}]);
		assert!(table.contains("not yet ruled"), "{table}");
	}
}
