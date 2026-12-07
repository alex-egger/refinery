//! Tests for the machine: whole games through the headless loop and the seam, rulings
//! that arrive a line at a time, and the after-action leaf on a store of its own.

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex};

use rig::tool::ToolContext;
use serde_json::json;
use sqlx::SqlitePool;
use tokio::sync::mpsc;

use super::after_action::run_after_action;
use super::machine::{GameEvent, GameSeed, play};
use super::ruling::{ParsedRuling, parse_rulings};
use super::side::{EndTool, SideOutcome, SideRun, SideRunner};
use super::*;
use crate::loop_v1::memory::{NewGame, NewMove, NewSide, RulingWord, Store, StoredMove};
use crate::loop_v1::wargame::scenario::Scenario;
use crate::loop_v1::wargame::tools::{AnalysisSlot, WriteAnalysisArgs};

/// The store a store test runs on.
fn store_on(pool: SqlitePool) -> Arc<Store> {
	Arc::new(Store::on(pool, "/work"))
}

fn scenario() -> Scenario {
	crate::loop_v1::wargame::scenario::parse(
		"title = \"The Test Strait\"\nturns = 2\nsituation = \"A strait and a convoy.\"\n\
		 [sides.blue]\nname = \"Bluefleet\"\nobjective = \"Move it.\"\ncan = \"Ships.\"\n\
		 cannot = \"No strikes.\"\nprivate = \"Yours alone.\"\n\
		 [sides.red]\nname = \"Redmar\"\nobjective = \"Stop it.\"\ncan = \"Guns.\"\n\
		 cannot = \"No mines.\"\nprivate = \"Red's own.\"\n",
	)
	.expect("a valid scenario")
}

/// The seed a test plays: a dollar of headroom, and watches that would wait a quarter hour.
fn seed(scenario: Scenario) -> GameSeed {
	GameSeed {
		scenario,
		slug: "test".into(),
		max_cost_usd: 1.0,
		spent: Arc::new(Mutex::new(0.0)),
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
	/// An analyst run, when one comes, files this analysis instead of a move.
	analysis: Option<WriteAnalysisArgs>,
}

impl Fake {
	fn game(script: BTreeMap<String, Vec<Option<&'static str>>>) -> Self {
		Self {
			script: Mutex::new(
				script
					.into_iter()
					.map(|(side, line)| (side, line.into()))
					.collect(),
			),
			cost_per_side: 0.1,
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
							cost_usd: self.cost_per_side,
							note: "the move was refused".into(),
						};
					}
				}
				SideOutcome {
					cost_usd: self.cost_per_side,
					note: String::new(),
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

#[tokio::test]
async fn a_whole_game_walks_every_transition_in_order() {
	let (events, seen) = mpsc::unbounded_channel::<GameEvent>();
	let seed = seed(scenario());
	play(
		seed,
		None,
		Fake::game(script_two_turns()),
		rulings_all(&[1, 2, 101, 102]),
		events,
	)
	.await
	.expect("played");
	let walked = seen_events(seen);
	assert!(
		matches!(
			&walked[..],
			[
				GameEvent::Started { .. },
				GameEvent::MovesTable { .. },
				GameEvent::AwaitingRuling { .. },
				GameEvent::Ruled { .. },
				GameEvent::MovesTable { .. },
				GameEvent::AwaitingRuling { .. },
				GameEvent::Ruled { .. },
				GameEvent::Finished { .. },
			]
		),
		"{walked:?}"
	);
	// The tables the game waited on were turn 1's and turn 2's, in that order.
	let tables: Vec<usize> = walked
		.iter()
		.filter_map(|event| match event {
			GameEvent::AwaitingRuling { turn, .. } => Some(*turn),
			_ => None,
		})
		.collect();
	assert_eq!(tables, vec![1, 2]);
	// The close says the game played out at two turns and what its runs spent.
	let GameEvent::Finished {
		reason,
		turns_played,
		cost_usd,
		..
	} = walked.last().expect("the close")
	else {
		panic!("the last event is the close: {:?}", walked.last());
	};
	assert_eq!(reason, "played out");
	assert_eq!(*turns_played, 2);
	assert!((*cost_usd - 0.4).abs() < 1e-9, "{cost_usd}");
	// Every move was ruled: the tables the Ruled events carried.
	let ruled: Vec<&StoredMove> = walked
		.iter()
		.flat_map(|event| match event {
			GameEvent::Ruled { moves, .. } => moves.iter().collect(),
			_ => Vec::new(),
		})
		.collect();
	assert_eq!(ruled.len(), 4);
	assert!(
		ruled.iter().all(|play| !play.outcome.is_empty()),
		"every move was ruled"
	);
}

#[tokio::test]
async fn a_side_that_does_not_move_is_said_so_and_the_game_goes_on() {
	let (events, seen) = mpsc::unbounded_channel::<GameEvent>();
	let mut script = script_two_turns();
	*script.get_mut("red").unwrap().get_mut(0).unwrap() = None;
	play(
		seed(scenario()),
		None,
		Fake::game(script),
		rulings_all(&[1, 2, 101, 102]),
		events,
	)
	.await
	.expect("played");
	let walked = seen_events(seen);
	// Turn 1 has one move from blue and a stated non-move from red; turn 2 has both.
	let tables: Vec<(String, Vec<String>)> = walked
		.iter()
		.filter_map(|event| match event {
			GameEvent::MovesTable { moves, notes, .. } => Some((
				moves
					.first()
					.map(|play| play.side_id.clone())
					.unwrap_or_default(),
				notes.clone(),
			)),
			_ => None,
		})
		.collect();
	assert_eq!(tables.len(), 2, "{walked:?}");
	assert_eq!(tables[0].0, "blue");
	assert_eq!(
		tables[0].1,
		vec!["`red` did not move this turn: the run ended without a move"],
		"{walked:?}"
	);
	assert_eq!(tables[1].0, "blue");
	assert!(tables[1].1.is_empty());
	// The game went on to its close.
	let GameEvent::Finished { turns_played, .. } = walked.last().expect("the close") else {
		panic!("the last event is the close: {:?}", walked.last());
	};
	assert_eq!(*turns_played, 2);
}

#[tokio::test]
async fn the_cost_cap_stops_the_game_and_says_so() {
	let (events, seen) = mpsc::unbounded_channel::<GameEvent>();
	let mut capped = seed(scenario());
	capped.max_cost_usd = 0.2;
	play(
		capped,
		None,
		Fake::game(script_two_turns()),
		rulings_all(&[1, 2, 101, 102]),
		events,
	)
	.await
	.expect("played");
	let walked = seen_events(seen);
	// Four runs at $0.10 each: the cap is reached inside the first turn's rulings, and no
	// second table is announced.
	assert!(
		matches!(
			&walked[..],
			[
				GameEvent::Started { .. },
				GameEvent::MovesTable { .. },
				GameEvent::AwaitingRuling { .. },
				GameEvent::Ruled { .. },
				GameEvent::Finished { .. },
			]
		),
		"{walked:?}"
	);
	let GameEvent::Finished {
		reason,
		turns_played,
		..
	} = walked.last().expect("the close")
	else {
		panic!("the last event is the close: {:?}", walked.last());
	};
	assert!(reason.starts_with("cost cap:"), "{reason}");
	assert_eq!(*turns_played, 1, "{walked:?}");
}

#[tokio::test]
async fn the_seam_plays_a_whole_game_through_the_handle() {
	let seed = seed(scenario());
	let (handle, join) = spawn_game_with(seed, None, Fake::game(script_two_turns()), None);
	let mut events = handle.subscribe().expect("the events are taken once");
	// The first table: two moves, numbered without a store as 1 and 2. Rulings may arrive
	// before the table does; the game takes them when it gets there.
	assert!(
		handle
			.submit_rulings("1 ok - stands\n2 ok - stands")
			.is_ok()
	);
	// A line that is not a ruling is refused with the line named, before it goes anywhere.
	assert!(handle.submit_rulings("3 whatever - no").is_err());
	let mut awaiting = 0;
	let mut ruled: Vec<StoredMove> = Vec::new();
	let mut finished = None;
	while let Some(event) = events.recv().await {
		match event {
			GameEvent::AwaitingRuling { turn, unruled, .. } => {
				awaiting += 1;
				let lines = unruled
					.iter()
					.map(|id| format!("{id} ok - stands"))
					.collect::<Vec<_>>()
					.join("\n");
				assert_eq!(unruled.len(), 2, "turn {turn} table");
				assert!(handle.submit_rulings(&lines).is_ok());
			}
			GameEvent::Ruled { moves, .. } => ruled.extend(moves),
			GameEvent::Finished { reason, .. } => {
				finished = Some(reason);
				break;
			}
			_ => {}
		}
	}
	join.await.expect("the game task").expect("played");
	assert!(awaiting >= 1, "the tables were announced: {awaiting}");
	assert_eq!(finished, Some("played out".to_string()));
	assert_eq!(ruled.len(), 4);
	assert!(
		ruled.iter().all(|play| !play.outcome.is_empty()),
		"every move was ruled through the handle"
	);
}

#[sqlx::test(migrations = "crates/memory/migrations")]
async fn the_after_action_leaf_writes_the_analysis_and_the_indicators(pool: SqlitePool) {
	let store = store_on(pool);
	let scenario = scenario();
	let sides: Vec<NewSide<'_>> = scenario
		.sides
		.iter()
		.map(|side| NewSide {
			side_id: &side.id,
			name: &side.name,
			objective: &side.objective,
			can: &side.can,
			cannot: &side.cannot,
			private_brief: &side.private_brief,
			model: "",
			label: &side.id,
		})
		.collect();
	let game_id = store
		.start_game(
			&NewGame {
				slug: "test",
				title: &scenario.title,
				situation: &scenario.situation,
				turns: scenario.turns,
				max_cost_usd: 1.0,
			},
			&sides,
		)
		.await
		.expect("the game's row");
	let play_id = store
		.add_move(&NewMove {
			game_id,
			turn: 1,
			side_id: "blue",
			intent: "Hold the flight.",
			argument: "The givens give four hours.",
			action: "The flight launches.",
		})
		.await
		.expect("a move");
	let _ = store
		.rule_move(play_id, RulingWord::Ok, "stands")
		.await
		.expect("ruled");
	let game = store
		.game_by_id(game_id)
		.await
		.expect("read")
		.expect("there");
	let slot = AnalysisSlot::default();
	let fake = Fake {
		script: Mutex::new(BTreeMap::new()),
		cost_per_side: 0.0,
		analysis: Some(WriteAnalysisArgs {
			decision_points: vec!["Where the flight went first.".into()],
			broken_assumptions: vec!["blue: the flight could be two places.".into()],
			indicators: vec![
				"blue: the flight's hours (patrol aircraft hours)".into(),
				"red: an observation without a query".into(),
			],
		}),
	};
	let analysis = run_after_action(Arc::clone(&store), &game, slot.clone(), &fake)
		.await
		.expect("written");
	assert_eq!(analysis.decision_points.len(), 1);
	assert_eq!(analysis.indicators.len(), 2);
	let stored = store
		.game_by_id(game_id)
		.await
		.expect("read")
		.expect("there");
	assert!(
		stored.analysis.contains("Decision points"),
		"{}",
		stored.analysis
	);
	assert!(stored.analysis.contains("blue"), "{}", stored.analysis);
	let for_watch = store.indicators_for_watch(game_id).await.expect("read");
	assert_eq!(for_watch.len(), 1, "only the indicator with a query");
	assert_eq!(for_watch[0].query, "patrol aircraft hours");
	assert_eq!(
		store.game_moves(game_id).await.expect("read")[0].outcome,
		"ok"
	);
}

#[test]
fn rulings_parse_and_refuse_with_the_line_named() {
	let parsed =
		parse_rulings("1 ok - stands\n #2 part -- half\n3 fail\n\n4 fail - because\n")
			.expect("parsed");
	assert_eq!(parsed.len(), 4);
	assert_eq!(parsed[0].move_id, 1);
	assert_eq!(parsed[0].word, RulingWord::Ok);
	assert_eq!(parsed[0].reason, "stands");
	assert_eq!(parsed[1].move_id, 2);
	assert_eq!(parsed[1].reason, "half");
	assert_eq!(parsed[2].reason, "");
	assert_eq!(parsed[3].word, RulingWord::Fail);
	let error = parse_rulings("1 yes - no").expect_err("refused");
	assert!(error.contains("`ok`, `part` or `fail`"), "{error}");
	let error = parse_rulings("move along").expect_err("refused");
	assert!(error.contains("is not a ruling"), "{error}");
}

#[tokio::test]
async fn a_game_whose_side_names_an_unknown_method_refuses() {
	let mut seeded = scenario();
	seeded.sides[0].skill = Some("not-a-method".into());
	let (events, _kept) = mpsc::unbounded_channel::<GameEvent>();
	let error = play(
		seed(seeded),
		None,
		Fake::game(BTreeMap::new()),
		rulings_all(&[1, 2, 101, 102]),
		events,
	)
	.await
	.expect_err("refused");
	assert!(error.contains("not-a-method"), "{error}");
	assert!(error.contains("blue"), "{error}");
}

/// A two-turn game played through the handle, rendered as the user reads it: the same drawing
/// functions the loop's game arm calls, over the events the machine emits. The lines the report
/// quotes are asserted here.
#[tokio::test]
async fn a_two_turn_game_reads_as_the_lines_the_user_sees() {
	let (handle, join) =
		spawn_game_with(seed(scenario()), None, Fake::game(script_two_turns()), None);
	let mut events = handle.subscribe().expect("the events are taken once");
	let mut said: Vec<String> = Vec::new();
	let mut stopped = None;
	while let Some(event) = events.recv().await {
		match event {
			GameEvent::Started {
				title,
				sides,
				turns,
				..
			} => said.extend(
				crate::loop_v1::tui::game::started_lines(&title, &sides, turns)
					.iter()
					.map(|line| line.to_string()),
			),
			GameEvent::MovesTable { .. } => {}
			GameEvent::AwaitingRuling {
				turn,
				moves,
				unruled,
			} => {
				let mut lines = crate::loop_v1::tui::game::moves_lines(turn, &moves, &[]);
				lines.push(crate::loop_v1::tui::game::ruling_ask(&unruled));
				said.extend(lines.iter().map(|line| line.to_string()));
				// The user's next line is a ruling, not a prompt: one a move, as the ask said.
				let reply = unruled
					.iter()
					.map(|id| format!("{id} ok - the argument stands on the givens"))
					.collect::<Vec<_>>()
					.join("\n");
				handle.submit_rulings(&reply).expect("the line is a ruling");
			}
			GameEvent::Ruled { turn, moves } => said.extend(
				crate::loop_v1::tui::game::moves_lines(turn, &moves, &[])
					.iter()
					.map(|line| line.to_string()),
			),
			GameEvent::Finished {
				reason,
				note,
				turns_played,
				cost_usd,
				written_to,
				watches,
			} => {
				said.extend(
					crate::loop_v1::tui::game::finished_lines(
						&reason,
						&note,
						turns_played,
						cost_usd,
						written_to.as_deref(),
						watches,
					)
					.iter()
					.map(|line| line.to_string()),
				);
				stopped = Some(reason);
				break;
			}
		}
	}
	join.await.expect("the game task").expect("played");
	assert_eq!(stopped, Some("played out".to_string()));
	let said = said.join("\n");
	for line in [
		"the game is on: \"The Test Strait\" — Bluefleet vs Redmar · 2 turns",
		"turn 1 · 2 moves · ruled by you",
		"you are the referee: rule #1 and #2 — `<n> ok|part|fail - reason`, one a line",
		"turn 1 · 2 moves · ruled by you",
		"ok",
		"the game is over: played out · 2 turns played · $0.4000 spent",
		"no log was written: the memory file did not keep this game",
		"no indicator of this game became a watch",
	] {
		assert!(said.contains(line), "missing `{line}` in:\n{said}");
	}
	assert!(
		!said.contains("Yours alone") && !said.contains("Red's own"),
		"no private brief reaches the user's lines:\n{said}"
	);
}

/// A whole game on the memory file: the machine closes the row, the after-action leaf writes
/// the analysis, each queryable indicator becomes one search watch named for the game, and the
/// log carries all of it. The log's file is the test's own and is removed.
#[sqlx::test(migrations = "crates/memory/migrations")]
async fn a_whole_game_on_the_store_runs_the_after_action_makes_watches_and_writes_the_log(
	pool: SqlitePool,
) {
	let store = store_on(pool);
	let (events, seen) = mpsc::unbounded_channel::<GameEvent>();
	let mut fake = Fake::game(script_two_turns());
	fake.analysis = Some(WriteAnalysisArgs {
		decision_points: vec!["Where the flight went first.".into()],
		broken_assumptions: vec!["blue: the flight could be two places.".into()],
		indicators: vec![
			"blue: the flight's hours (patrol aircraft hours)".into(),
			"red: an observation without a query".into(),
		],
	});
	play(
		seed(scenario()),
		Some(Arc::clone(&store)),
		fake,
		rulings_all(&[1, 2, 3, 4]),
		events,
	)
	.await
	.expect("played");
	// The start named the game's row; the close says what became of the game's indicators.
	let walked = seen_events(seen);
	let started = walked.first().expect("the game started").clone();
	let GameEvent::Started {
		game_id: Some(game_id),
		..
	} = started
	else {
		panic!("the start names the game's row: {:?}", walked.first());
	};
	let finished = walked.last().expect("the close").clone();
	let GameEvent::Finished {
		turns_played,
		cost_usd,
		written_to,
		watches,
		..
	} = finished
	else {
		panic!("the last event is the close: {:?}", walked.last());
	};
	assert_eq!(turns_played, 2);
	assert!((cost_usd - 0.4).abs() < 1e-9, "{cost_usd}");
	// The log was written, with the analysis in it and the moves ruled; the test leaves no file.
	let path = written_to.expect("the log's file");
	let written = std::fs::read_to_string(&path).expect("the log is readable");
	assert!(written.contains("# The Test Strait"), "{written}");
	assert!(written.contains("Decision points"), "{written}");
	assert!(written.contains("ok — stands on the givens"), "{written}");
	let _ = std::fs::remove_file(&path);
	assert_eq!(watches, 1, "one indicator carries a query");
	// The row is closed, the analysis is in it, and the watch is a search watch.
	let row = store
		.game_by_id(game_id)
		.await
		.expect("read")
		.expect("there");
	assert_eq!(row.stop_reason, "played out");
	assert!(row.analysis.contains("Decision points"), "{}", row.analysis);
	let for_watch = store.indicators_for_watch(game_id).await.expect("read");
	assert_eq!(for_watch.len(), 1);
	let named = store
		.watch_named(&format!("test #{game_id}: the flight's hours"))
		.await
		.expect("read");
	assert_eq!(
		named.expect("the watch exists").kind,
		crate::loop_v1::memory::WatchKind::Search
	);
}

/// What the game's runs spend is recorded as it plays, so an end can close a game honestly at
/// the figure the machine itself wrote.
#[tokio::test]
async fn the_runs_spending_is_recorded_as_the_game_plays() {
	let game_seed = seed(scenario());
	let spent = Arc::clone(&game_seed.spent);
	let (events, _kept) = mpsc::unbounded_channel::<GameEvent>();
	play(
		game_seed,
		None,
		Fake::game(script_two_turns()),
		rulings_all(&[1, 2, 101, 102]),
		events,
	)
	.await
	.expect("played");
	let recorded = *spent.lock().unwrap_or_else(|error| error.into_inner());
	assert!(
		(recorded - 0.4).abs() < 1e-9,
		"the machine wrote what its runs spent: {recorded}"
	);
}
