//! Tests for the machine: whole games through the headless loop and the seam, rulings
//! that arrive a line at a time, and the after-action leaf on a store of its own.

use std::borrow::Cow;
use std::collections::{BTreeMap, VecDeque};
use std::sync::{
	Arc, Mutex,
	atomic::{AtomicUsize, Ordering},
};

use rig::tool::{RegisteredTool, ToolContext};
use serde_json::json;
use sqlx::SqlitePool;
use tokio::sync::mpsc;

use super::after_action::run_after_action;
use super::machine::{GameEvent, GameSeed, play};
use super::ruling::{ParsedRuling, parse_rulings};
use super::side::{
	EndTool, SideOutcome, SideRun, SideRunner, Spend, file_text_move, leaf_model,
};
use super::*;
use crate::briefing::{SidePrompt, moves_table, side_instructions, side_prompt};
use crate::scenario::Scenario;
use crate::tools::{AnalysisSlot, MakeMove, MoveSlot, WriteAnalysisArgs};
use refinery_base::ModelSpec;
use refinery_base::dotenv::Env;
use refinery_memory::{NewGame, NewMove, NewSide, RulingWord, Store, StoredMove};

/// The store a store test runs on.
fn store_on(pool: SqlitePool) -> Arc<Store> {
	Arc::new(Store::on(pool, "/work"))
}

fn scenario() -> Scenario {
	crate::scenario::parse(
		"title = \"The Test Strait\"\nturns = 2\nsituation = \"A strait and a convoy.\"\n\
		 [sides.blue]\nname = \"Bluefleet\"\nobjective = \"Move it.\"\ncan = \"Ships.\"\n\
		 cannot = \"No strikes.\"\nprivate = \"Yours alone.\"\n\
		 [sides.red]\nname = \"Redmar\"\nobjective = \"Stop it.\"\ncan = \"Guns.\"\n\
		 cannot = \"No mines.\"\nprivate = \"Red's own.\"\n",
	)
	.expect("a valid scenario")
}

/// The seed a test plays: a dollar of headroom, watches that would wait a quarter hour, and a
/// game answered by a hosted provider on the default model. The slug is the game's own: a log
/// is named by slug and row number, and tests run side by side, each on a fresh store whose
/// first game is numbered the same, so one slug for all would have them write over each other.
fn seed(scenario: Scenario) -> GameSeed {
	static GAMES: AtomicUsize = AtomicUsize::new(0);
	let game = GAMES.fetch_add(1, Ordering::Relaxed);
	GameSeed {
		scenario,
		slug: format!("test-{game}"),
		max_cost_usd: 1.0,
		max_tokens: None,
		model: ModelSpec::Kimi,
		on_this_machine: false,
		ledger: Ledger::default(),
		watch_minutes: 15,
	}
}

/// A runner whose sides file the moves scripted for them, the next one a turn, or none at all.
/// A side ends its run the way the model would: by calling the tool the run ends itself with.
struct Fake {
	/// Per side id, the intents to file in order, one a turn; `None` for a turn the side will
	/// not move.
	script: Mutex<BTreeMap<String, VecDeque<Option<&'static str>>>>,
	/// What each side's run costs.
	cost_per_side: f64,
	/// The tokens each side's run reads and writes, and how many of them the cache served.
	tokens_per_side: u64,
	cached_per_side: u64,
	/// An analyst run, when one comes, files this analysis instead of a move.
	analysis: Option<WriteAnalysisArgs>,
}

impl Fake {
	/// What a side's run of this fake spent.
	fn spend(&self) -> Spend {
		Spend {
			cost_usd: self.cost_per_side,
			tokens: self.tokens_per_side,
			cached_tokens: self.cached_per_side,
		}
	}

	fn game(script: BTreeMap<String, Vec<Option<&'static str>>>) -> Self {
		Self {
			script: Mutex::new(
				script
					.into_iter()
					.map(|(side, line)| (side, line.into()))
					.collect(),
			),
			cost_per_side: 0.1,
			tokens_per_side: 0,
			cached_per_side: 0,
			analysis: None,
		}
	}
}

impl SideRunner for Fake {
	async fn run_side(&self, run: SideRun) -> SideOutcome {
		match run.end_tool {
			EndTool::Move { tool } => {
				let intent = self
					.script
					.lock()
					.unwrap_or_else(|error| error.into_inner())
					.get_mut(&*run.label)
					.and_then(|line| line.pop_front())
					.flatten();
				if let Some(intent) = intent {
					let mut ctx = ToolContext::default();
					let filed = tool
						.execute(
							json!({
								"intent": intent,
								"argument": "The givens give it.",
								"action": "Something filmed.",
								"private_note": "a note to myself",
							})
							.to_string(),
							&mut ctx,
						)
						.await;
					if filed.is_error() {
						return SideOutcome {
							spend: self.spend(),
							note: "the move was refused".into(),
							wrote_move_as_text: false,
						};
					}
				}
				SideOutcome {
					spend: self.spend(),
					..SideOutcome::default()
				}
			}
			EndTool::Analysis { tool } => {
				if let Some(args) = &self.analysis {
					let mut ctx = ToolContext::default();
					let _ = tool
						.execute(
							json!({
								"decision_points": args.decision_points,
								"broken_assumptions": args.broken_assumptions,
								"indicators": args.indicators,
							})
							.to_string(),
							&mut ctx,
						)
						.await;
				}
				SideOutcome::default()
			}
			// The white cell is driven by its own tests; the sides' fake never meets one.
			EndTool::Rule { .. } => SideOutcome::default(),
		}
	}
}

/// The referee's side of the machine, loaded with an `ok` ruling a number: the machine finds a
/// ruling waiting at each table, as it does when the handle hands lines in. A ruling for a move
/// that does not want one is dropped, so a number the game never files is harmless.
fn rulings_all(ids: &[i64]) -> mpsc::UnboundedReceiver<ParsedRuling> {
	let (rulings_tx, rulings_rx) = mpsc::unbounded_channel();
	for id in ids {
		let _ = rulings_tx.send(ParsedRuling {
			move_id: *id,
			word: RulingWord::Ok,
			reason: "stands on the givens".into(),
		});
	}
	rulings_rx
}

/// The events a played game left behind: the machine sends them all before it returns.
fn seen_events(mut seen: mpsc::UnboundedReceiver<GameEvent>) -> Vec<GameEvent> {
	let mut walked = Vec::new();
	while let Ok(event) = seen.try_recv() {
		walked.push(event);
	}
	walked
}

/// Take away the log a played game wrote, so the test leaves no file in the workspace.
fn remove_log(walked: &[GameEvent]) {
	for event in walked {
		if let GameEvent::Finished {
			written_to: Some(path),
			..
		} = event
		{
			let _ = std::fs::remove_file(path);
		}
	}
}

/// A two-turn game with both sides moving each turn.
fn script_two_turns() -> BTreeMap<String, Vec<Option<&'static str>>> {
	BTreeMap::from([
		(
			"blue".to_string(),
			vec![Some("Hold the flight."), Some("Change course.")],
		),
		(
			"red".to_string(),
			vec![Some("Hold the flight."), Some("Change course.")],
		),
	])
}

/// How many turns of moves the gate's long table holds: what a side reads at turn 21 of a
/// thirty-turn game, three sides a turn.
const LONG_TABLE_TURNS: usize = 20;

/// The scenario the gate's long sample plays: three sides and thirty turns, the side under the
/// gate first. It is the shape of a long game, so the prompt the gate hands is the one a side
/// reads late in one.
fn long_scenario() -> Scenario {
	crate::scenario::parse(
		"title = \"The Gate Strait\"\nturns = 30\nsituation = \"A strait and a convoy.\"\n\
		 [sides.blue]\nname = \"Bluefleet\"\nobjective = \"Bring it through.\"\n\
		 can = \"Ships.\"\ncannot = \"No strikes.\"\nprivate = \"Your relief crew is short.\"\n\
		 [sides.red]\nname = \"Redmar\"\nobjective = \"Stop it.\"\n\
		 can = \"Ships.\"\ncannot = \"No mines.\"\nprivate = \"Red's own.\"\n\
		 [sides.green]\nname = \"Greenmark\"\nobjective = \"Keep the peace.\"\n\
		 can = \"Ships.\"\ncannot = \"No force.\"\nprivate = \"Green's own.\"\n",
	)
	.expect("a scenario")
}

/// A table as long as a long game's: `turns` turns of three sides, every move ruled. The gate
/// hands it to a side's leaf, because a model that calls the tool on turn 1 may stop calling it
/// once the table in front of it is long.
fn a_long_table(turns: usize) -> String {
	let sides = ["blue", "red", "green"];
	let mut moves = Vec::with_capacity(turns * sides.len());
	for turn in 1..=turns {
		for (index, side) in sides.iter().enumerate() {
			let id = (turn as i64 - 1) * sides.len() as i64 + index as i64 + 1;
			moves.push(StoredMove {
				id,
				turn: turn as i64,
				side_id: (*side).to_string(),
				intent: format!("Turn {turn}: {side} presses the narrows."),
				argument: format!("The givens of turn {turn} leave {side} the initiative."),
				action: format!("A film of the next hour shows {side}'s ships closing."),
				outcome: ["ok", "part", "fail"][(id % 3) as usize].to_string(),
				ruling: format!("ruled on the givens of turn {turn}"),
			});
		}
	}
	moves_table(&moves)
}

mod air_gap;
mod machine;
mod ruling;
mod store;
