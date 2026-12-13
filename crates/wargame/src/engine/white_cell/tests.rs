use super::super::{GameHandle, machine, side, spawn_game_with};
use super::*;
use crate::scenario::parse;
use rig::tool::ToolContext;

fn scenario() -> Scenario {
	parse(
		"title = \"The Test Strait\"\nturns = 2\nsituation = \"A strait and a convoy.\"\n\
			 ground_truth = \"The batteries are short.\"\n\
			 [sides.blue]\nname = \"Bluefleet\"\nobjective = \"Move it.\"\ncan = \"Ships.\"\n\
			 cannot = \"No strikes.\"\nprivate = \"Yours alone.\"\n\
			 [sides.red]\nname = \"Redmar\"\nobjective = \"Stop it.\"\ncan = \"Guns.\"\n\
			 cannot = \"No mines.\"\nprivate = \"Red's own.\"\n",
	)
	.expect("a valid scenario")
}

fn play(id: i64, outcome: &str) -> StoredMove {
	StoredMove {
		id,
		turn: 1,
		side_id: "blue".into(),
		intent: "Hold the flight.".into(),
		argument: "The givens give four hours.".into(),
		action: "The flight launches.".into(),
		outcome: outcome.into(),
		ruling: String::new(),
	}
}

/// A game handle to hand rulings to, on an idle game that asks for no move.
fn handle(scenario: &Scenario) -> GameHandle {
	struct Inert;
	impl SideRunner for Inert {
		async fn run_side(&self, _run: SideRun) -> side::SideOutcome {
			side::SideOutcome::default()
		}
	}
	spawn_game_with(
		machine::GameSeed {
			scenario: scenario.clone(),
			slug: "test".into(),
			max_cost_usd: 1.0,
			max_tokens: None,
			model: refinery_base::ModelSpec::Kimi,
			on_this_machine: false,
			ledger: super::super::Ledger::default(),
			watch_minutes: 15,
		},
		None,
		Inert,
		None,
	)
	.0
}

/// A white cell that rules every move in its list, once each, by calling its `rule` tool
/// the way the model would.
struct Ruling(Vec<i64>);

impl SideRunner for Ruling {
	async fn run_side(&self, run: SideRun) -> side::SideOutcome {
		let EndTool::Rule { tool } = run.end_tool else {
			panic!("the white cell ends in rule");
		};
		let mut ctx = ToolContext::default();
		for id in &self.0 {
			let _ = tool
				.execute(
					serde_json::json!({
						"move": id,
						"outcome": "ok",
						"reason": "stands on the givens",
					})
					.to_string(),
					&mut ctx,
				)
				.await;
		}
		side::SideOutcome {
			spend: side::Spend {
				cost_usd: 0.01,
				..side::Spend::default()
			},
			..side::SideOutcome::default()
		}
	}
}

/// A white cell that rules only the first move in its list, whatever it is asked.
struct HalfRuled(Vec<i64>);

impl SideRunner for HalfRuled {
	async fn run_side(&self, run: SideRun) -> side::SideOutcome {
		let EndTool::Rule { tool } = run.end_tool else {
			panic!("the white cell ends in rule");
		};
		let mut ctx = ToolContext::default();
		if let Some(id) = self.0.first() {
			let _ = tool
				.execute(
					serde_json::json!({
						"move": id,
						"outcome": "part",
						"reason": "half",
					})
					.to_string(),
					&mut ctx,
				)
				.await;
		}
		side::SideOutcome::default()
	}
}

#[tokio::test]
async fn the_white_cell_rules_the_table_and_hands_the_rulings_over() {
	let scenario = scenario();
	let moves = vec![play(3, ""), play(4, "")];
	let count = rule_the_table(
		&scenario,
		&moves,
		vec![3, 4],
		&handle(&scenario),
		&Ruling(vec![3, 4]),
		None,
		None,
	)
	.await
	.expect("ruled");
	assert_eq!(count, 2);
}

#[tokio::test]
async fn a_run_that_ends_short_is_tried_once_more_and_then_handed_back() {
	let scenario = scenario();
	let moves = vec![play(3, ""), play(4, "")];
	// Each try rules the table's first move, so a ruling lands even though the run
	// came up short, and the second try is the sentence the user reads.
	let error = rule_the_table(
		&scenario,
		&moves,
		vec![3, 4],
		&handle(&scenario),
		&HalfRuled(vec![3, 4]),
		None,
		None,
	)
	.await
	.expect_err("a twice-short white cell comes back to the user");
	assert!(error.to_string().contains("ended short twice"), "{error}");
	assert!(error.to_string().contains("ruled"), "{error}");
}

#[tokio::test]
async fn a_table_with_nothing_pending_costs_nothing_and_rules_nothing() {
	let scenario = scenario();
	let count = rule_the_table(
		&scenario,
		&[],
		vec![],
		&handle(&scenario),
		&Ruling(vec![]),
		None,
		None,
	)
	.await
	.expect("nothing to rule");
	assert_eq!(count, 0);
}

#[tokio::test]
async fn the_prompt_holds_the_truth_the_sides_and_the_table_but_no_private_brief() {
	let scenario = scenario();
	let moves = vec![play(3, "")];
	let slot = RulingSlot::new(vec![3]);
	let seen = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
	struct Spy(std::sync::Arc<std::sync::Mutex<String>>);
	impl SideRunner for Spy {
		async fn run_side(&self, run: SideRun) -> side::SideOutcome {
			*self.0.lock().unwrap() = format!("{}{}", run.instructions, run.prompt);
			side::SideOutcome::default()
		}
	}
	let _ = run_white_cell(
		&scenario,
		&moves,
		&[3],
		slot,
		&Spy(seen.clone()),
		None,
		None,
	)
	.await;
	let said = seen.lock().unwrap().clone();
	assert!(said.contains("The batteries are short."), "{said}");
	assert!(said.contains("may not: No mines."), "{said}");
	assert!(said.contains("#3"), "{said}");
	assert!(said.contains("not yet ruled"), "{said}");
	assert!(
		!said.contains("Yours alone"),
		"a side's private brief never reaches the white cell: {said}"
	);
	assert!(said.contains("you score no side"), "{said}");
}
