//! The game's loop: `Idle -> Running(turn n) -> AwaitingRuling -> ... -> AfterAction -> Done`.
//!
//! Each turn runs the sides in parallel, and a side's one way to end its turn is its `make_move`
//! tool. The referee rules the committed table with `<n> ok|part|fail - reason`, one a line; an
//! unruled move is asked for again. Two referees are built in: a closure, which is the headless
//! way and how the tests drive the machine, and a channel of already-parsed rulings, which is
//! what the TUI's [`GameHandle`] feeds. The machine itself never talks to a model: it drives a
//! [`SideRunner`], and the real runner behind it is a briefed run.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::Arc;

use futures::future::join_all;
use rig::tool::RegisteredTool;
use tokio::sync::{mpsc, watch};

use crate::loop_v1::{
	budget::SubagentRunLimits,
	dotenv::Env,
	memory::{Analysis, GameRow, NewGame, NewMove, NewSide, RulingWord, Store, StoredMove},
	model::ModelSpec,
	session::{SessionScope, spawn_with_session_scope},
	skills,
	tools::delegate::{Brief, run_briefed},
	tools::workspace::workspace_root,
};

use super::{
	briefing::{SIDE_TOOLS, SidePrompt, moves_table, side_instructions, side_prompt},
	scenario::Scenario,
	tools::{AnalysisSlot, MakeMove, MoveSlot, WriteAnalysis},
};

/// The most turns of run one side gets. A side that argues this long is not playing a move.
const SIDE_MAX_TURNS: usize = 30;
/// What a side may read into its context, as any read-only leaf.
const SIDE_MAX_TOKENS: u64 = 250_000;
/// How many times the referee is asked at one table with moves still unruled before the game
/// moves on and leaves them unruled. One more ask than a silent referee deserves.
const MOST_ASKS: usize = 2;

/// Where the machine stands. Every transition the tests check is one of these arms.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Phase {
	Idle,
	Running { turn: usize },
	AwaitingRuling { turn: usize },
	AfterAction,
	Done,
}

/// What the game tells a listener. A TUI awaits these; the machine's own trace of phases is what
/// the transition tests read.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum GameEvent {
	/// The value before the game begins.
	Idle,
	Started {
		game_id: Option<i64>,
		title: String,
		turns: usize,
	},
	/// A turn's moves are in and committed; the table is as the log shows it.
	MovesTable {
		turn: usize,
		table: String,
	},
	/// The referee is asked to rule; `unruled` names the moves that still want a ruling.
	AwaitingRuling {
		turn: usize,
		table: String,
		unruled: Vec<i64>,
	},
	/// Rulings were applied; `unruled` counts what still wants one.
	Ruled {
		turn: usize,
		unruled: usize,
	},
	Finished {
		reason: String,
	},
}

/// One parsed ruling: which move, what word, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ParsedRuling {
	pub(crate) move_id: i64,
	pub(crate) word: RulingWord,
	pub(crate) reason: String,
}

/// Parse the referee's lines: `<n> ok|part|fail - reason`, one a line. The `-` may be `--` or an
/// em dash and the reason may be empty; a line that is not a ruling is refused with the line
/// named, so the referee can fix it and send the lot again.
pub(crate) fn parse_rulings(text: &str) -> Result<Vec<ParsedRuling>, String> {
	let mut out = Vec::new();
	for line in text.lines() {
		let line = line.trim();
		if line.is_empty() {
			continue;
		}
		let error = || {
			format!(
				"`{line}` is not a ruling: a ruling is `<n> ok|part|fail - reason`, one a line, \
				 with `n` a move's number from the table"
			)
		};
		let mut words = line.split_whitespace();
		let number = words
			.next()
			.ok_or_else(error)?
			.trim_start_matches('#')
			.parse::<i64>()
			.map_err(|_| error())?;
		let word = RulingWord::parse(words.next().ok_or_else(error)?).ok_or_else(|| {
			format!(
				"`{line}` does not rule: the word is `ok`, `part` or `fail`, and nothing else"
			)
		})?;
		let rest = words.collect::<Vec<_>>().join(" ");
		let reason = rest
			.strip_prefix("---")
			.or_else(|| rest.strip_prefix("--"))
			.or_else(|| rest.strip_prefix('-'))
			.or_else(|| rest.strip_prefix('—'))
			.unwrap_or(&rest)
			.trim()
			.to_string();
		out.push(ParsedRuling {
			move_id: number,
			word,
			reason,
		});
	}
	Ok(out)
}

/// What a run hands the machine when it comes back. The move itself travels by its slot; this
/// carries what the run cost, and what ended it when no move was filed.
#[derive(Debug, Clone, Default)]
pub(crate) struct SideOutcome {
	pub(crate) cost_usd: f64,
	pub(crate) note: String,
}

/// How a run ends itself: the typed tool the model calls, and the slot the machine reads beside
/// it. The tool is the model's way in; the slot is the machine's way to read, and how a fake
/// runner files a move without a model in the loop.
#[derive(Clone)]
pub(crate) enum EndTool {
	Move {
		tool: RegisteredTool,
		slot: MoveSlot,
	},
	Analysis {
		tool: RegisteredTool,
		slot: AnalysisSlot,
	},
	/// The run ends in prose: its output is the report.
	None,
}

/// One run the machine or the after-action leaf asks the runner for.
#[derive(Clone)]
pub(crate) struct SideRun {
	/// The ledger label, as `blue` or `analyst`.
	pub(crate) label: Cow<'static, str>,
	/// The game turn the run is in, for the record.
	pub(crate) turn: usize,
	pub(crate) instructions: String,
	pub(crate) prompt: String,
	pub(crate) model: Option<ModelSpec>,
	pub(crate) limits: SubagentRunLimits,
	/// The named native tools the run may call, besides its ending tool.
	pub(crate) tools: Vec<Cow<'static, str>>,
	pub(crate) end_tool: EndTool,
}

/// How a side's turn is run. The machine calls this; the real runner is a briefed run, and the
/// tests put a fake in its place.
pub(crate) trait SideRunner: Send + Sync + 'static {
	fn run_side(&self, run: SideRun) -> impl Future<Output = SideOutcome> + Send;
}

/// The runner a real game runs on: each side is a briefed run under the caller's session scope.
pub(crate) struct RealRunner {
	pub(crate) env: Env,
}

impl SideRunner for RealRunner {
	async fn run_side(&self, run: SideRun) -> SideOutcome {
		let brief = Brief {
			label: run.label,
			instructions: run.instructions,
			prompt: run.prompt,
			tools: run.tools,
			extra_tools: match run.end_tool {
				EndTool::Move { tool, .. } | EndTool::Analysis { tool, .. } => vec![tool],
				EndTool::None => Vec::new(),
			},
			model: run.model,
			limits: run.limits,
		};
		let report = run_briefed(brief, &self.env).await;
		let note = match report.final_report {
			// The run ended itself the way it was told to; the slot has what it filed.
			Some(_) => String::new(),
			None => first_words(&report.output),
		};
		SideOutcome {
			cost_usd: report.cost_usd,
			note,
		}
	}
}

/// The first sentence or so of a run's output, for the note that says why no move was filed.
fn first_words(text: &str) -> String {
	let line = text
		.lines()
		.find(|line| !line.trim().is_empty())
		.unwrap_or("");
	let mut cut: String = line.trim().chars().take(160).collect();
	if line.trim().chars().count() > 160 {
		cut.push('…');
	}
	cut
}

/// Who rules. The closure is the headless way; the channel is the TUI's.
pub(crate) enum Referee {
	Asked(Box<AskRuling>),
	Lines(mpsc::UnboundedReceiver<ParsedRuling>),
}

/// The headless referee: asked at each table with the moves that still want a ruling.
pub(crate) type AskRuling = dyn FnMut(&[StoredMove]) -> Vec<ParsedRuling> + Send;

/// A game to start: the scenario read, the name it is played under, and the cap it runs to.
pub(crate) struct GameSeed {
	pub(crate) scenario: Scenario,
	pub(crate) slug: String,
	pub(crate) max_cost_usd: f64,
}

/// What a played game came to.
#[derive(Debug, Clone)]
pub(crate) struct GameSummary {
	pub(crate) game_id: Option<i64>,
	pub(crate) turns_played: usize,
	pub(crate) stop_reason: String,
	pub(crate) cost_usd: f64,
	pub(crate) moves: Vec<StoredMove>,
	/// The machine's phases in the order it stood in them: the trace the transition tests read.
	pub(crate) phases: Vec<Phase>,
	/// The file the log was written to, when a store kept the game.
	pub(crate) written_to: Option<std::path::PathBuf>,
}

/// The machine. It owns the phase and everything the phases read.
struct Engine {
	seed: GameSeed,
	store: Option<Arc<Store>>,
	events: watch::Sender<GameEvent>,
	phase: Phase,
	phases: Vec<Phase>,
	game_id: Option<i64>,
	/// Every move so far, with its ruling once it has one.
	moves: Vec<StoredMove>,
	/// Each side's private notes, for its own eyes in later turns.
	notes: BTreeMap<String, Vec<String>>,
	/// The instructions per side, with its method body already read.
	instructions: BTreeMap<String, String>,
	cost: f64,
	stop_reason: String,
	written_to: Option<std::path::PathBuf>,
}

impl Engine {
	fn new(
		seed: GameSeed,
		store: Option<Arc<Store>>,
		events: watch::Sender<GameEvent>,
	) -> Self {
		Self {
			phases: vec![Phase::Idle],
			seed,
			store,
			events,
			phase: Phase::Idle,
			game_id: None,
			moves: Vec::new(),
			notes: BTreeMap::new(),
			instructions: BTreeMap::new(),
			cost: 0.0,
			stop_reason: String::new(),
			written_to: None,
		}
	}

	fn emit(&self, event: GameEvent) {
		let _ = self.events.send(event);
	}

	fn stand_in(&mut self, phase: Phase) {
		self.phase = phase.clone();
		self.phases.push(phase);
	}

	/// `Idle -> Running { turn 1 }`. The methods the scenario names are read first: a game whose
	/// side names a method that is not installed refuses before any row is written.
	async fn begin(&mut self) -> Result<(), String> {
		if self.phase != Phase::Idle {
			return Err("the game has already begun".into());
		}
		let workspace = workspace_root().clone();
		for side in &self.seed.scenario.sides {
			let instructions = match &side.skill {
				Some(skill) => {
					let body = skills::bodies(&workspace, std::slice::from_ref(skill))
						.map_err(|error| {
							format!(
								"the method `{skill}` named for side `{}` is not installed ({error})",
								side.id
							)
						})?;
					side_instructions(&self.seed.scenario, side, Some(&body))
				}
				None => side_instructions(&self.seed.scenario, side, None),
			};
			self.instructions.insert(side.id.clone(), instructions);
		}

		if let Some(store) = &self.store {
			let new_sides: Vec<NewSide<'_>> = self
				.seed
				.scenario
				.sides
				.iter()
				.map(|side| NewSide {
					side_id: &side.id,
					name: &side.name,
					objective: &side.objective,
					can: &side.can,
					cannot: &side.cannot,
					private_brief: &side.private_brief,
					model: side.model.as_deref().unwrap_or(""),
					label: &side.id,
				})
				.collect();
			let game_id = store
				.start_game(
					&NewGame {
						slug: &self.seed.slug,
						title: &self.seed.scenario.title,
						situation: &self.seed.scenario.situation,
						turns: self.seed.scenario.turns,
						max_cost_usd: self.seed.max_cost_usd,
					},
					&new_sides,
				)
				.await
				.map_err(|error| format!("the game's row could not be written ({error})"))?;
			self.game_id = Some(game_id);
		}
		self.stand_in(Phase::Running { turn: 1 });
		self.emit(GameEvent::Started {
			game_id: self.game_id,
			title: self.seed.scenario.title.clone(),
			turns: self.seed.scenario.turns,
		});
		Ok(())
	}

	/// One turn: every side runs in parallel, the moves land, and the table is committed.
	async fn play_turn(&mut self, runner: &impl SideRunner, turn: usize) {
		let Phase::Running { turn: standing } = &self.phase else {
			return;
		};
		if *standing != turn {
			return;
		}
		if let Some(store) = &self.store {
			let _ = store.start_turn(self.game_id.unwrap_or(0), turn).await;
		}
		let remaining = (self.seed.max_cost_usd - self.cost).max(0.01);
		let history = moves_table(&self.moves);
		let mut runs = Vec::new();
		for side in &self.seed.scenario.sides {
			let slot = MoveSlot::new();
			let tool = RegisteredTool::from_tool(MakeMove { slot: slot.clone() });
			let own_notes = self
				.notes
				.get(&side.id)
				.map(|notes| notes.join("\n\n"))
				.unwrap_or_default();
			let prompt = side_prompt(&SidePrompt {
				scenario: &self.seed.scenario,
				side,
				turn,
				history: &history,
				own_notes: &own_notes,
			});
			runs.push((
				side.id.clone(),
				slot.clone(),
				SideRun {
					label: Cow::Owned(side.id.clone()),
					turn,
					instructions: self.instructions[&side.id].clone(),
					prompt,
					model: side.model.as_deref().and_then(|name| name.parse().ok()),
					limits: SubagentRunLimits {
						max_turns: SIDE_MAX_TURNS,
						max_tokens: Some(SIDE_MAX_TOKENS),
						max_cost_usd: Some(remaining),
					},
					tools: SIDE_TOOLS.iter().map(|name| Cow::Borrowed(*name)).collect(),
					end_tool: EndTool::Move { tool, slot },
				},
			));
		}
		let outcomes = join_all(
			runs.iter()
				.map(|(_, _, run)| runner.run_side(run.clone()))
				.collect::<Vec<_>>(),
		)
		.await;
		self.absorb_turn(turn, runs, outcomes).await;
	}

	/// Take the turn's outcomes: file the moves, keep the private notes, add up the cost, and
	/// commit the table. `Running -> AwaitingRuling`.
	async fn absorb_turn(
		&mut self,
		turn: usize,
		runs: Vec<(String, MoveSlot, SideRun)>,
		outcomes: Vec<SideOutcome>,
	) {
		let mut no_moves = String::new();
		let mut turn_moves: Vec<StoredMove> = Vec::new();
		for ((side_id, slot, _), outcome) in runs.into_iter().zip(outcomes) {
			self.cost += outcome.cost_usd.max(0.0);
			let Some(move_call) = slot.take() else {
				no_moves.push_str(&format!(
					"\n`{side_id}` did not move this turn: {}\n",
					if outcome.note.is_empty() {
						"the run ended without a move".to_string()
					} else {
						outcome.note.clone()
					}
				));
				continue;
			};
			if !move_call.private_note.is_empty() {
				self.notes
					.entry(side_id.clone())
					.or_default()
					.push(move_call.private_note.clone());
			}
			let id = match (&self.store, self.game_id) {
				(Some(store), Some(game_id)) => store
					.add_move(&NewMove {
						game_id,
						turn,
						side_id: &side_id,
						intent: &move_call.intent,
						argument: &move_call.argument,
						action: &move_call.action,
					})
					.await
					.unwrap_or(0),
				// No store, as in a state-machine test: numbers the turn alone gives.
				_ => (turn as i64 - 1) * 100 + turn_moves.len() as i64 + 1,
			};
			turn_moves.push(StoredMove {
				id,
				turn: turn as i64,
				side_id: side_id.clone(),
				intent: move_call.intent,
				argument: move_call.argument,
				action: move_call.action,
				outcome: String::new(),
				ruling: String::new(),
			});
		}
		self.moves.extend(turn_moves.iter().cloned());
		let mut committed = moves_table(&turn_moves);
		committed.push_str(&no_moves);
		self.stand_in(Phase::AwaitingRuling { turn });
		self.emit(GameEvent::MovesTable {
			turn,
			table: committed.clone(),
		});
		let unruled = turn_moves.iter().map(|play| play.id).collect();
		self.emit(GameEvent::AwaitingRuling {
			turn,
			table: committed,
			unruled,
		});
	}

	/// Collect rulings for `turn` until nothing is unruled, the referee stops answering, or the
	/// asked referee has twice said nothing. `AwaitingRuling -> Running { turn + 1 }`, or to
	/// `AfterAction` when the turns are out or the cap is reached.
	async fn collect_rulings(&mut self, referee: &mut Referee, turn: usize) {
		let mut asks = 0usize;
		loop {
			let pending: Vec<StoredMove> = self
				.moves
				.iter()
				.filter(|play| play.turn == turn as i64 && play.outcome.is_empty())
				.cloned()
				.collect();
			if pending.is_empty() || asks >= MOST_ASKS {
				break;
			}
			asks += 1;
			match referee {
				Referee::Asked(ask) => {
					let got = ask(&pending);
					if got.is_empty() {
						break;
					}
					self.apply(&got).await;
				}
				Referee::Lines(lines) => {
					// The referee answers as the lines come; the table is asked for again by
					// staying here until nothing is unruled or the referee stops answering.
					loop {
						let still: Vec<StoredMove> = self
							.moves
							.iter()
							.filter(|play| play.turn == turn as i64 && play.outcome.is_empty())
							.cloned()
							.collect();
						if still.is_empty() {
							break;
						}
						match lines.recv().await {
							Some(ruling) => self.apply(&[ruling]).await,
							// The referee stopped answering: what is unruled stays unruled.
							None => break,
						}
					}
					break;
				}
			}
		}
		let unruled = self
			.moves
			.iter()
			.filter(|play| play.turn == turn as i64 && play.outcome.is_empty())
			.count();
		self.emit(GameEvent::Ruled { turn, unruled });

		let played_out = turn >= self.seed.scenario.turns;
		let capped = self.cost >= self.seed.max_cost_usd;
		let next = if capped {
			self.stop_reason = format!(
				"cost cap: ${:.4} of the ${:.2} cap was reached after turn {turn}",
				self.cost, self.seed.max_cost_usd
			);
			Phase::AfterAction
		} else if played_out {
			self.stop_reason = "played out".to_string();
			Phase::AfterAction
		} else {
			Phase::Running { turn: turn + 1 }
		};
		self.stand_in(next);
	}

	/// Write one ruling into the moves and the store. A ruling for a move that does not want
	/// one is dropped: the table names the moves that want ruling, and nothing else takes one.
	async fn apply(&mut self, rulings: &[ParsedRuling]) {
		for ruling in rulings {
			let Some(play) = self
				.moves
				.iter_mut()
				.find(|play| play.id == ruling.move_id && play.outcome.is_empty())
			else {
				continue;
			};
			play.outcome = ruling.word.name().to_string();
			play.ruling = ruling.reason.clone();
			if let Some(store) = &self.store {
				let _ = store.rule_move(play.id, ruling.word, &play.ruling).await;
			}
		}
	}

	/// `AfterAction -> Done`: the game is closed, and its log written to the workspace.
	async fn finish(&mut self) {
		if self.phase != Phase::AfterAction {
			return;
		}
		if let (Some(store), Some(game_id)) = (&self.store, self.game_id) {
			let _ = store
				.finish_game(game_id, &self.stop_reason, self.cost)
				.await;
			if let Ok(Some(row)) = store.game_by_id(game_id).await {
				self.written_to =
					super::log::write_game_file(store, &row, workspace_root().as_path())
						.await
						.ok();
			}
		}
		let reason = if self.stop_reason.is_empty() {
			"finished".to_string()
		} else {
			self.stop_reason.clone()
		};
		self.stand_in(Phase::Done);
		self.emit(GameEvent::Finished { reason });
	}

	fn summary(&self) -> GameSummary {
		GameSummary {
			game_id: self.game_id,
			turns_played: self
				.moves
				.iter()
				.map(|play| play.turn as usize)
				.max()
				.unwrap_or(0),
			stop_reason: self.stop_reason.clone(),
			cost_usd: self.cost,
			moves: self.moves.clone(),
			phases: self.phases.clone(),
			written_to: self.written_to.clone(),
		}
	}
}

/// Drive the whole machine to `Done` with the runner and the referee given. This is the headless
/// path: a caller that hands in a ruling closure plays a whole game.
pub(crate) async fn play(
	seed: GameSeed,
	store: Option<Arc<Store>>,
	runner: impl SideRunner,
	mut referee: Referee,
	events: watch::Sender<GameEvent>,
) -> Result<GameSummary, String> {
	let mut game = Engine::new(seed, store, events);
	game.begin().await?;
	loop {
		match game.phase.clone() {
			Phase::Idle => return Err("the game never began".into()),
			Phase::Running { turn } => game.play_turn(&runner, turn).await,
			Phase::AwaitingRuling { turn } => game.collect_rulings(&mut referee, turn).await,
			Phase::AfterAction => game.finish().await,
			Phase::Done => break,
		}
	}
	Ok(game.summary())
}

/// What the TUI holds: the events to await, and where the referee's lines go.
#[derive(Clone)]
pub(crate) struct GameHandle {
	events: watch::Receiver<GameEvent>,
	rulings: mpsc::UnboundedSender<ParsedRuling>,
}

impl GameHandle {
	/// A receiver of the game's events: `MovesTable`, `AwaitingRuling`, `Finished`.
	pub(crate) fn subscribe(&self) -> watch::Receiver<GameEvent> {
		self.events.clone()
	}

	/// Hand in rulings, `<n> ok|part|fail - reason`, one a line. The count accepted comes back,
	/// or the sentence saying which line was wrong. An unruled move is asked for again: the game
	/// stays at its table until every move there is ruled.
	pub(crate) fn submit_rulings(&self, lines: &str) -> Result<usize, String> {
		let parsed = parse_rulings(lines)?;
		let count = parsed.len();
		for ruling in parsed {
			let _ = self.rulings.send(ruling);
		}
		Ok(count)
	}
}

/// Start a game on a task and hand back the seam: the events to await, and where rulings go.
/// The task runs under `scope` when one is given, so the sides' tools still ask inside the
/// caller's tab.
pub(crate) fn spawn_game(
	seed: GameSeed,
	store: Option<Arc<Store>>,
	env: Env,
	scope: Option<SessionScope>,
) -> (
	GameHandle,
	tokio::task::JoinHandle<Result<GameSummary, String>>,
) {
	spawn_game_with(seed, store, RealRunner { env }, scope)
}

/// [`spawn_game`] with the runner named, so a test plays a whole game through the handle
/// without a provider behind it.
pub(crate) fn spawn_game_with<R: SideRunner>(
	seed: GameSeed,
	store: Option<Arc<Store>>,
	runner: R,
	scope: Option<SessionScope>,
) -> (
	GameHandle,
	tokio::task::JoinHandle<Result<GameSummary, String>>,
) {
	let (events_tx, events) = watch::channel(GameEvent::Idle);
	let (rulings_tx, rulings_rx) = mpsc::unbounded_channel();
	let run =
		async move { play(seed, store, runner, Referee::Lines(rulings_rx), events_tx).await };
	let join = match scope {
		Some(scope) => spawn_with_session_scope(scope, run),
		None => tokio::spawn(run),
	};
	(
		GameHandle {
			events,
			rulings: rulings_tx,
		},
		join,
	)
}

/// The after-action leaf: one briefed run over the whole log that writes the analysis and the
/// indicators through its `write_analysis` tool. `slot` is made by the caller, so a test can
/// fill it with a fake runner; the leaf's answer never reaches a side.
pub(crate) async fn run_after_action<R: SideRunner>(
	store: Arc<Store>,
	game: &GameRow,
	slot: AnalysisSlot,
	runner: &R,
) -> Result<Analysis, String> {
	let sides = store.game_sides(game.id).await.unwrap_or_default();
	let moves = store.game_moves(game.id).await.unwrap_or_default();
	let log = moves_table(&moves);
	let mut who = String::new();
	for side in &sides {
		who.push_str(&format!(
			"- {} (`{}`): {}\n  may argue with: {}\n  may not: {}\n",
			side.name, side.side_id, side.objective, side.can, side.cannot,
		));
	}
	let instructions = format!(
		"You are the after-action leaf of the played matrix game `{}`. Read the log you are \
		 handed and write what the game teaches: the decision points it turned on, the \
		 assumptions each side held that broke, and the indicators to watch next time, each \
		 with a query when one can be run.\n\n\
		 You end your run by calling `write_analysis` once. {}",
		game.title,
		super::briefing::SIDE_RULES,
	);
	let prompt = format!(
		"The game `{}` (from `{}`, {} turns planned) has been played. Its sides:\n\n{}\n\
		 The moves and the rulings:\n\n{log}\nWrite the analysis with `write_analysis`.",
		game.title, game.slug, game.turns, who
	);
	let tool = RegisteredTool::from_tool(WriteAnalysis { slot: slot.clone() });
	let run = SideRun {
		label: Cow::Borrowed("analyst"),
		turn: 0,
		instructions,
		prompt,
		model: None,
		limits: SubagentRunLimits {
			max_turns: SIDE_MAX_TURNS,
			max_tokens: Some(SIDE_MAX_TOKENS),
			max_cost_usd: None,
		},
		tools: SIDE_TOOLS.iter().map(|name| Cow::Borrowed(*name)).collect(),
		end_tool: EndTool::Analysis {
			tool,
			slot: slot.clone(),
		},
	};
	let outcome = runner.run_side(run).await;
	let analysis = slot
		.0
		.lock()
		.unwrap_or_else(|error| error.into_inner())
		.take()
		.ok_or_else(|| {
			format!(
				"the after-action leaf wrote no analysis: {}",
				if outcome.note.is_empty() {
					"the run ended without calling write_analysis"
				} else {
					&outcome.note
				}
			)
		})?;
	let _ = store.store_analysis(game.id, &analysis).await;
	Ok(analysis)
}

#[cfg(test)]
mod tests {
	use std::sync::atomic::{AtomicUsize, Ordering};

	use super::*;
	use crate::loop_v1::wargame::tools::{
		MakeMoveArgs, WriteAnalysisArgs, make_move_in, write_analysis_in,
	};
	use sqlx::SqlitePool;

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
		let (events, _watcher) = watch::channel(GameEvent::Idle);
		let seed = GameSeed {
			scenario: scenario(),
			slug: "test".into(),
			max_cost_usd: 1.0,
		};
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
		let (events, _watcher) = watch::channel(GameEvent::Idle);
		let seed = GameSeed {
			scenario: scenario(),
			slug: "test".into(),
			max_cost_usd: 1.0,
		};
		let mut script = script_two_turns();
		script.get_mut(&1).unwrap().insert("red".to_string(), None);
		let summary = play(seed, None, Fake::game(script), Ruler::rules_all(), events)
			.await
			.expect("played");
		// Turn 1 has one move from blue and a stated non-move from red; turn 2 has both.
		let first: Vec<&StoredMove> =
			summary.moves.iter().filter(|play| play.turn == 1).collect();
		assert_eq!(first.len(), 1, "{:?}", summary.moves);
		assert_eq!(first[0].side_id, "blue");
		assert_eq!(summary.moves.len(), 3);
		assert_eq!(summary.phases.last(), Some(&Phase::Done));
	}

	#[tokio::test]
	async fn the_cost_cap_stops_the_game_and_says_so() {
		let (events, _watcher) = watch::channel(GameEvent::Idle);
		let seed = GameSeed {
			scenario: scenario(),
			slug: "test".into(),
			max_cost_usd: 0.2,
		};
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
		let (events, _watcher) = watch::channel(GameEvent::Idle);
		let seed = GameSeed {
			scenario: scenario(),
			slug: "test".into(),
			max_cost_usd: 1.0,
		};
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
		let seed = GameSeed {
			scenario: scenario(),
			slug: "test".into(),
			max_cost_usd: 1.0,
		};
		let (handle, join) = spawn_game_with(seed, None, Fake::game(script_two_turns()), None);
		let mut events = handle.subscribe();
		assert_eq!(*events.borrow(), GameEvent::Idle);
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
		while let Ok(()) = events.changed().await {
			match events.borrow().clone() {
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
				GameEvent::Finished { reason } => {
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
		let (events, _watcher) = watch::channel(GameEvent::Idle);
		let error = play(
			GameSeed {
				scenario: seeded,
				slug: "test".into(),
				max_cost_usd: 1.0,
			},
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
}
