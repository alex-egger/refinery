//! Tests for the machine: whole games through the headless loop and the seam, rulings
//! that arrive a line at a time, and the after-action leaf on a store of its own.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use sqlx::SqlitePool;
use tokio::sync::mpsc;

use super::after_action::run_after_action;
use super::machine::{GameEvent, GameSeed, Phase, play};
use super::ruling::{ParsedRuling, Referee, parse_rulings};
use super::side::{EndTool, SideOutcome, SideRun, SideRunner};
use super::*;
use crate::loop_v1::memory::{NewGame, NewMove, NewSide, RulingWord, Store, StoredMove};
use crate::loop_v1::wargame::scenario::Scenario;
use crate::loop_v1::wargame::tools::{
	AnalysisSlot, MakeMoveArgs, WriteAnalysisArgs, make_move_in, write_analysis_in,
};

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

/// A runner whose sides file one move a turn from a script, or none at all.
struct Fake {
	/// Per turn, per side id: the intent to file, or `None` for a side that will not move.
	script: BTreeMap<usize, BTreeMap<String, Option<&'static str>>>,
	/// What each side's run costs.
	cost_per_side: f64,
	/// An analyst run, when one comes, files this analysis instead of a move.
	analysis: Option<WriteAnalysisArgs>,
}

impl Fake {
	fn game(script: BTreeMap<usize, BTreeMap<String, Option<&'static str>>>) -> Self {
		Self {
			script,
			cost_per_side: 0.1,
			analysis: None,
		}
	}
}

impl SideRunner for Fake {
	async fn run_side(&self, run: SideRun) -> SideOutcome {
		match run.end_tool {
			EndTool::Move { slot, .. } => {
				let intent = self
					.script
					.get(&run.turn)
					.and_then(|sides| sides.get(&*run.label))
					.copied()
					.flatten();
				if let Some(intent) = intent {
					let filed = make_move_in(
						&slot,
						&MakeMoveArgs {
							intent: intent.into(),
							argument: "The givens give it.".into(),
							action: "Something filmed.".into(),
							private_note: Some(format!("note from turn {}", run.turn)),
						},
					);
					if filed.is_err() {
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
			EndTool::Analysis { slot, .. } => {
				if let Some(args) = &self.analysis {
					let _ = write_analysis_in(&slot, args);
				}
				SideOutcome::default()
			}
			// The white cell is driven by its own tests; the sides' fake never meets one.
			EndTool::Rule { .. } => SideOutcome::default(),
			EndTool::None => SideOutcome::default(),
		}
	}
}

/// A referee that rules everything `ok`, counting how many times it was asked.
struct Ruler {
	count: Arc<AtomicUsize>,
	/// How many rulings to give on each ask: fewer than the table's moves asks again.
	per_ask: usize,
}

impl Ruler {
	fn rules_all() -> Referee {
		Self {
			count: Arc::new(AtomicUsize::new(0)),
			per_ask: usize::MAX,
		}
		.into_referee()
	}

	fn into_referee(self) -> Referee {
		let count = Arc::clone(&self.count);
		let per_ask = self.per_ask;
		Referee::Asked(Box::new(move |pending: &[StoredMove]| {
			count.fetch_add(1, Ordering::SeqCst);
			pending
				.iter()
				.take(per_ask)
				.map(|play| ParsedRuling {
					move_id: play.id,
					word: RulingWord::Ok,
					reason: "stands on the givens".into(),
				})
				.collect()
		}))
	}
}

fn script_two_turns() -> BTreeMap<usize, BTreeMap<String, Option<&'static str>>> {
	let side = |what: &'static str| {
		BTreeMap::from([
			("blue".to_string(), Some(what)),
			("red".to_string(), Some(what)),
		])
	};
	BTreeMap::from([(1, side("Hold the flight.")), (2, side("Change course."))])
}

#[tokio::test]
async fn a_whole_game_walks_every_transition_in_order() {
	let (events, _kept) = mpsc::unbounded_channel::<GameEvent>();
	let seed = seed(scenario());
	let summary = play(
		seed,
		None,
		Fake::game(script_two_turns()),
		Ruler::rules_all(),
		events,
	)
	.await
	.expect("played");
	assert_eq!(
		summary.phases,
		vec![
			Phase::Idle,
			Phase::Running { turn: 1 },
			Phase::AwaitingRuling { turn: 1 },
			Phase::Running { turn: 2 },
			Phase::AwaitingRuling { turn: 2 },
			Phase::AfterAction,
			Phase::Done,
		],
		"{:?}",
		summary.phases
	);
	assert_eq!(summary.turns_played, 2);
	assert_eq!(summary.moves.len(), 4);
	assert_eq!(summary.stop_reason, "played out");
	assert!(
		(summary.cost_usd - 0.4).abs() < 1e-9,
		"{}",
		summary.cost_usd
	);
	assert!(
		summary.moves.iter().all(|play| !play.outcome.is_empty()),
		"every move was ruled"
	);
}

#[tokio::test]
async fn a_side_that_does_not_move_is_said_so_and_the_game_goes_on() {
	let (events, _kept) = mpsc::unbounded_channel::<GameEvent>();
	let seed = seed(scenario());
	let mut script = script_two_turns();
	script.get_mut(&1).unwrap().insert("red".to_string(), None);
	let summary = play(seed, None, Fake::game(script), Ruler::rules_all(), events)
		.await
		.expect("played");
	// Turn 1 has one move from blue and a stated non-move from red; turn 2 has both.
	let first: Vec<&StoredMove> = summary.moves.iter().filter(|play| play.turn == 1).collect();
	assert_eq!(first.len(), 1, "{:?}", summary.moves);
	assert_eq!(first[0].side_id, "blue");
	assert_eq!(summary.moves.len(), 3);
	assert_eq!(summary.phases.last(), Some(&Phase::Done));
}

#[tokio::test]
async fn the_cost_cap_stops_the_game_and_says_so() {
	let (events, _kept) = mpsc::unbounded_channel::<GameEvent>();
	let mut capped = seed(scenario());
	capped.max_cost_usd = 0.2;
	let seed = capped;
	let summary = play(
		seed,
		None,
		Fake::game(script_two_turns()),
		Ruler::rules_all(),
		events,
	)
	.await
	.expect("played");
	// Four runs at $0.10 each: the cap is reached inside the first turn's rulings.
	assert_eq!(summary.turns_played, 1, "{:?}", summary.moves);
	assert!(
		summary.stop_reason.starts_with("cost cap:"),
		"{}",
		summary.stop_reason
	);
	assert_eq!(summary.phases.last(), Some(&Phase::Done));
	assert!(
		summary
			.phases
			.windows(2)
			.any(|pair| pair[0] == Phase::AwaitingRuling { turn: 1 }
				&& pair[1] == Phase::AfterAction)
	);
}

#[tokio::test]
async fn an_unruled_move_is_asked_for_again() {
	let (events, _kept) = mpsc::unbounded_channel::<GameEvent>();
	let seed = seed(scenario());
	let mut script = script_two_turns();
	script.remove(&2);
	let ruler = Ruler {
		count: Arc::new(AtomicUsize::new(0)),
		per_ask: 1,
	};
	let count = Arc::clone(&ruler.count);
	let summary = play(seed, None, Fake::game(script), ruler.into_referee(), events)
		.await
		.expect("played");
	// Turn 1 has two moves; a referee that rules one a line is asked again for the other.
	assert!(
		count.load(Ordering::SeqCst) >= 2,
		"the table was asked for again"
	);
	assert!(
		summary.moves.iter().all(|play| !play.outcome.is_empty()),
		"every move was ruled in the end"
	);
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
			GameEvent::Finished { reason, .. } => {
				finished = Some(reason);
				break;
			}
			_ => {}
		}
	}
	let summary = join.await.expect("the game task").expect("played");
	assert!(awaiting >= 1, "the tables were announced: {awaiting}");
	assert_eq!(finished, Some("played out".to_string()));
	assert_eq!(summary.phases.last(), Some(&Phase::Done));
	assert_eq!(summary.moves.len(), 4);
	assert!(
		summary.moves.iter().all(|play| !play.outcome.is_empty()),
		"every move was ruled through the handle"
	);
}

#[sqlx::test]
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
		script: BTreeMap::new(),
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
		Ruler::rules_all(),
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
#[sqlx::test]
async fn a_whole_game_on_the_store_runs_the_after_action_makes_watches_and_writes_the_log(
	pool: SqlitePool,
) {
	let store = store_on(pool);
	let (events, mut seen) = mpsc::unbounded_channel::<GameEvent>();
	let mut fake = Fake::game(script_two_turns());
	fake.analysis = Some(WriteAnalysisArgs {
		decision_points: vec!["Where the flight went first.".into()],
		broken_assumptions: vec!["blue: the flight could be two places.".into()],
		indicators: vec![
			"blue: the flight's hours (patrol aircraft hours)".into(),
			"red: an observation without a query".into(),
		],
	});
	let summary = play(
		seed(scenario()),
		Some(Arc::clone(&store)),
		fake,
		Ruler::rules_all(),
		events,
	)
	.await
	.expect("played");
	let game_id = summary.game_id.expect("the game is kept");
	// The log was written, with the analysis in it and the moves ruled; the test leaves no file.
	let path = summary.written_to.expect("the log's file");
	let written = std::fs::read_to_string(&path).expect("the log is readable");
	assert!(written.contains("# The Test Strait"), "{written}");
	assert!(written.contains("Decision points"), "{written}");
	assert!(written.contains("ok — stands on the givens"), "{written}");
	let _ = std::fs::remove_file(&path);
	// The finished event says what became of the game's indicators.
	let mut last = None;
	while let Ok(event) = seen.try_recv() {
		last = Some(event);
	}
	let (turns_played, cost_usd, written_to, watches) = match last {
		Some(GameEvent::Finished {
			turns_played,
			cost_usd,
			written_to,
			watches,
			..
		}) => (turns_played, cost_usd, written_to, watches),
		other => panic!("the last event is the close: {other:?}"),
	};
	assert_eq!(turns_played, 2);
	assert!((cost_usd - 0.4).abs() < 1e-9, "{cost_usd}");
	assert_eq!(written_to, Some(path));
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
	let summary = play(
		game_seed,
		None,
		Fake::game(script_two_turns()),
		Ruler::rules_all(),
		events,
	)
	.await
	.expect("played");
	assert!(
		(summary.cost_usd - 0.4).abs() < 1e-9,
		"{}",
		summary.cost_usd
	);
	let recorded = *spent.lock().unwrap_or_else(|error| error.into_inner());
	assert!(
		(recorded - 0.4).abs() < 1e-9,
		"the machine wrote what its runs spent: {recorded}"
	);
}
