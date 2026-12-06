//! The machine: the phases and the events a game walks, the [`Engine`] that drives them
//! turn by turn, and the headless [`play`] loop a caller drives a whole game through.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use futures::future::join_all;
use rig::tool::RegisteredTool;
use tokio::sync::mpsc;

use crate::loop_v1::wargame::{
	briefing::{SIDE_TOOLS, SidePrompt, moves_table, side_instructions, side_prompt},
	scenario::Scenario,
	tools::{MakeMove, MoveSlot},
};
use crate::loop_v1::{
	budget::SubagentRunLimits,
	memory::{NewGame, NewMove, NewSide, Store, StoredMove, WatchKind},
	skills,
	tools::workspace::workspace_root,
};

use super::after_action::run_after_action;
use super::ruling::{ParsedRuling, Referee};
use super::side::{EndTool, SideOutcome, SideRun, SideRunner};
use super::{SIDE_MAX_TOKENS, SIDE_MAX_TURNS};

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
/// the transition tests read. Every event carries the state it is about, so a listener that
/// missed an earlier one still draws what stands.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum GameEvent {
	Started {
		game_id: Option<i64>,
		title: String,
		turns: usize,
		/// The sides by name, in file order.
		sides: Vec<String>,
	},
	/// A turn's moves are in and committed. A side that filed no move is named in `notes`.
	MovesTable {
		turn: usize,
		moves: Vec<StoredMove>,
		notes: Vec<String>,
	},
	/// The referee is asked to rule; `unruled` names the moves that still want a ruling.
	AwaitingRuling {
		turn: usize,
		moves: Vec<StoredMove>,
		unruled: Vec<i64>,
	},
	/// Rulings were applied to the turn's table as carried; a move whose `outcome` is empty
	/// still wants one.
	Ruled { turn: usize, moves: Vec<StoredMove> },
	Finished {
		reason: String,
		/// What went wrong beside the stop itself, as an after-action that did not run.
		note: String,
		turns_played: usize,
		cost_usd: f64,
		/// The file the log was written to, when a store kept the game.
		written_to: Option<std::path::PathBuf>,
		/// How many of the after-action's indicators became watches.
		watches: usize,
	},
}

/// A game to start: the scenario read, the name it is played under, the cap it runs to, the
/// cell the machine records what the runs spend into, so a listener can end the game honestly,
/// and the minutes a watch made from this game's indicators waits between runs.
pub(crate) struct GameSeed {
	pub(crate) scenario: Scenario,
	pub(crate) slug: String,
	pub(crate) max_cost_usd: f64,
	pub(crate) spent: Arc<Mutex<f64>>,
	pub(crate) watch_minutes: u32,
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
	events: mpsc::UnboundedSender<GameEvent>,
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
		events: mpsc::UnboundedSender<GameEvent>,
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

	/// Record what the runs have spent so far in the cell the handle reads, so `/game end` can
	/// close a game at a figure the machine wrote itself.
	fn note_spent(&self) {
		*self
			.seed
			.spent
			.lock()
			.unwrap_or_else(|error| error.into_inner()) = self.cost;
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
			sides: self
				.seed
				.scenario
				.sides
				.iter()
				.map(|side| side.name.clone())
				.collect(),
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
		let mut no_moves: Vec<String> = Vec::new();
		let mut turn_moves: Vec<StoredMove> = Vec::new();
		for ((side_id, slot, _), outcome) in runs.into_iter().zip(outcomes) {
			self.cost += outcome.cost_usd.max(0.0);
			let Some(move_call) = slot.take() else {
				no_moves.push(format!(
					"`{side_id}` did not move this turn: {}",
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
		self.note_spent();
		self.stand_in(Phase::AwaitingRuling { turn });
		self.emit(GameEvent::MovesTable {
			turn,
			moves: turn_moves.clone(),
			notes: no_moves.clone(),
		});
		let unruled = turn_moves.iter().map(|play| play.id).collect();
		self.emit(GameEvent::AwaitingRuling {
			turn,
			moves: turn_moves,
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
		let turn_moves: Vec<StoredMove> = self
			.moves
			.iter()
			.filter(|play| play.turn == turn as i64)
			.cloned()
			.collect();
		self.emit(GameEvent::Ruled {
			turn,
			moves: turn_moves,
		});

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

	/// `AfterAction -> Done`: the game is closed, the after-action leaf writes its analysis
	/// and its indicators, each queryable one becomes a watch, and the log is written to the
	/// workspace with all of it in.
	async fn finish(&mut self, runner: &impl SideRunner) {
		if self.phase != Phase::AfterAction {
			return;
		}
		let mut note = String::new();
		let mut watches = 0usize;
		if let (Some(store), Some(game_id)) = (&self.store, self.game_id) {
			let _ = store
				.finish_game(game_id, &self.stop_reason, self.cost)
				.await;
			if let Ok(Some(row)) = store.game_by_id(game_id).await {
				let slot = crate::loop_v1::wargame::tools::AnalysisSlot::default();
				if let Err(error) =
					run_after_action(Arc::clone(store), &row, slot.clone(), runner).await
				{
					note = format!("the after-action leaf did not run: {error}");
				} else {
					match store.indicators_for_watch(game_id).await {
						Ok(indicators) => {
							for indicator in indicators {
								let named = format!(
									"{} #{id}: {text}",
									self.seed.slug,
									id = game_id,
									text = indicator.text,
								);
								if store
									.add_watch(
										&named,
										WatchKind::Search,
										&indicator.query,
										"",
										self.seed.watch_minutes.max(1) as i64,
									)
									.await
									.unwrap_or(None)
									.is_some()
								{
									watches += 1;
								}
							}
						}
						Err(error) => {
							note =
								format!("the game's indicators could not be read ({error})");
						}
					}
				}
				// The row is read again, so the log carries the analysis the leaf wrote.
				if let Ok(Some(closed)) = store.game_by_id(game_id).await {
					self.written_to = crate::loop_v1::wargame::log::write_game_file(
						store,
						&closed,
						workspace_root().as_path(),
					)
					.await
					.ok();
				}
			}
		}
		self.note_spent();
		let reason = if self.stop_reason.is_empty() {
			"finished".to_string()
		} else {
			self.stop_reason.clone()
		};
		let turns_played = self
			.moves
			.iter()
			.map(|play| play.turn as usize)
			.max()
			.unwrap_or(0);
		self.stand_in(Phase::Done);
		self.emit(GameEvent::Finished {
			reason,
			note,
			turns_played,
			cost_usd: self.cost,
			written_to: self.written_to.clone(),
			watches,
		});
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
	events: mpsc::UnboundedSender<GameEvent>,
) -> Result<GameSummary, String> {
	let mut game = Engine::new(seed, store, events);
	game.begin().await?;
	loop {
		match game.phase.clone() {
			Phase::Idle => return Err("the game never began".into()),
			Phase::Running { turn } => game.play_turn(&runner, turn).await,
			Phase::AwaitingRuling { turn } => game.collect_rulings(&mut referee, turn).await,
			Phase::AfterAction => game.finish(&runner).await,
			Phase::Done => break,
		}
	}
	Ok(game.summary())
}
