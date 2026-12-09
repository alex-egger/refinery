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
