use super::*;
use crate::wargame::scenario::parse;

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

/// A side's prompt keeps the head it shares with that side's earlier turns: what changes
/// from turn to turn comes last, so a serving engine's prefix cache keeps the situation and
/// the table instead of reading them again every turn.
#[test]
fn a_prompt_keeps_its_head_from_turn_to_turn_and_puts_the_turn_last() {
	let scenario = scenario();
	let blue = &scenario.sides[0];
	let first = side_prompt(&SidePrompt {
		scenario: &scenario,
		side: blue,
		turn: 1,
		history: "",
		own_notes: "",
	});
	let second = side_prompt(&SidePrompt {
		scenario: &scenario,
		side: blue,
		turn: 2,
		history: "",
		own_notes: "",
	});
	assert!(
		first.starts_with("The situation:\n\nA strait and a convoy."),
		"{first}"
	);
	// Everything up to the turn line is the same text in both turns.
	let head = first
		.split_once("\nThis is turn ")
		.map(|(head, _)| head)
		.expect("the turn line is there");
	assert!(second.starts_with(head), "{second}");
	assert!(first.contains("This is turn 1 of 2."), "{first}");
	assert!(second.contains("This is turn 2 of 2."), "{second}");
	// And the turn line follows what the side alone holds.
	assert!(
		first.find("This is turn 1 of 2.") > first.find("Your own brief"),
		"{first}"
	);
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

/// The block that names the sides is one shape in a prompt and one in a log, and neither
/// carries a side's private brief.
#[test]
fn the_sides_block_names_each_side_and_its_givens_and_no_brief() {
	let scenario = scenario();
	let lines: Vec<SideLine<'_>> = scenario.sides.iter().map(SideLine::from).collect();
	let plain = sides_block(&lines, false);
	assert!(
		plain.contains("- Bluefleet (`blue`): Move the convoy."),
		"{plain}"
	);
	assert!(plain.contains("may argue with: Six escorts."), "{plain}");
	assert!(plain.contains("may not: No mines."), "{plain}");
	assert!(!plain.contains("short on hours"), "{plain}");
	let markdown = sides_block(&lines, true);
	assert!(
		markdown.contains("- **Bluefleet** (`blue`) — Move the convoy."),
		"{markdown}"
	);
}
