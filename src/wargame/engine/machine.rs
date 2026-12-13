//! The machine: the phases and the events a game walks, the [`Engine`] that drives them
//! turn by turn, and the headless [`play`] loop a caller drives a whole game through.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::Arc;

use futures::future::join_all;
use rig::tool::RegisteredTool;
use tokio::sync::mpsc;

use crate::wargame::{
	briefing::{SidePrompt, moves_table, side_instructions, side_prompt},
	game_model::side_models,
	scenario::Scenario,
	tools::{MakeMove, MoveSlot},
};
use crate::{
	memory::{NewGame, NewMove, NewSide, RulingWord, Store, StoredMove, WatchKind},
	model::ModelSpec,
	skills,
	tools::workspace::workspace_root,
};

use super::after_action::run_after_action;
use super::ruling::ParsedRuling;
use super::side::{EndTool, SideOutcome, SideRun, SideRunner, Spend};
use super::{Ledger, MIN_RUN_BUDGET, MIN_RUN_TOKENS};

/// Where the machine stands. The loop's `match` walks these arms, and the events a listener
/// sees mirror them.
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
	/// One ruling landed on the turn's table, and `left` moves there still want one. A table is
	/// ruled a line at a time, so a listener is told as each word lands and not only when the
	/// table is whole.
	RulingTaken {
		turn: usize,
		move_id: i64,
		word: RulingWord,
		reason: String,
		left: usize,
	},
	/// The turn's table as it stands once the referee has answered or stopped answering: a move
	/// whose `outcome` is empty still wants one.
	Ruled { turn: usize, moves: Vec<StoredMove> },
	Finished {
		reason: String,
		/// What went wrong beside the stop itself, as an after-action that did not run, or a
		/// store that would not take a row.
		note: String,
		turns_played: usize,
		cost_usd: f64,
		/// The tokens every leaf of the game read and wrote, and how many of them the provider's
		/// prompt cache served: what a game on an unpriced server is read by.
		tokens_used: u64,
		cached_tokens: u64,
		/// The file the log was written to, when a store kept the game.
		written_to: Option<std::path::PathBuf>,
		/// How many of the after-action's indicators became watches.
		watches: usize,
	},
}

/// A game to start: the scenario read, the name it is played under, the cap it runs to, the
/// cell every leaf of the game records what it spends into, and the minutes a watch made from
/// this game's indicators waits between runs.
pub(crate) struct GameSeed {
	pub(crate) scenario: Scenario,
	pub(crate) slug: String,
	pub(crate) max_cost_usd: f64,
	/// The most the game's leaves may read and write between them, when one is set. A model on
	/// this machine reports no cost, so this is the cap that stops a game played on one.
	pub(crate) max_tokens: Option<u64>,
	/// The cell every leaf of the game records what it spends into.
	pub(crate) ledger: Ledger,
	pub(crate) watch_minutes: u32,
	/// The model every leaf that names none of its own runs on, as the game was configured. It
	/// is what the game's row records, and what a side that names no model runs on.
	pub(crate) model: ModelSpec,
	/// Whether the game is answered by the model on this machine: a side that names anything
	/// else is refused, and nothing a leaf writes may leave it.
	pub(crate) on_this_machine: bool,
}

/// The machine. It owns the phase and everything the phases read.
struct Engine {
	seed: GameSeed,
	store: Option<Arc<Store>>,
	events: mpsc::UnboundedSender<GameEvent>,
	phase: Phase,
	game_id: Option<i64>,
	/// Every move so far, with its ruling once it has one.
	moves: Vec<StoredMove>,
	/// Each side's private notes, for its own eyes in later turns.
	notes: BTreeMap<String, Vec<String>>,
	/// The instructions per side, with its method body already read.
	instructions: BTreeMap<String, String>,
	/// The model each side's leaf runs on, resolved when the game begins and before a row is
	/// written. What the side's row records, and what its run is given.
	side_models: BTreeMap<String, ModelSpec>,
	/// What went wrong beside the stop itself. A game that cannot go on says why and closes;
	/// these are the smaller wrongs it carried to its close.
	warnings: Vec<String>,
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
			seed,
			store,
			events,
			phase: Phase::Idle,
			game_id: None,
			moves: Vec::new(),
			notes: BTreeMap::new(),
			instructions: BTreeMap::new(),
			side_models: BTreeMap::new(),
			warnings: Vec::new(),
			stop_reason: String::new(),
			written_to: None,
		}
	}

	/// What every leaf of the game has spent so far. The ledger is the one figure: the sides,
	/// the white cell and the after-action all add to it, so the caps count the whole game.
	fn spend(&self) -> f64 {
		self.seed.ledger.figures().cost_usd
	}

	/// The tokens every leaf of the game has read and written so far.
	fn tokens(&self) -> u64 {
		self.seed.ledger.figures().tokens
	}

	fn add_spend(&self, spend: Spend) {
		self.seed.ledger.add(spend);
	}

	/// What the game's cost cap has left. Never below zero.
	fn remaining(&self) -> f64 {
		(self.seed.max_cost_usd - self.spend()).max(0.0)
	}

	/// What the game's token cap has left, when it has one. Never below zero.
	fn remaining_tokens(&self) -> Option<u64> {
		self.seed
			.max_tokens
			.map(|cap| cap.saturating_sub(self.tokens()))
	}

	/// Which cap the game reached, in the words its close line carries. The cost cap is named
	/// where both stand at once; the token cap is what stops a game on an unpriced server.
	fn cap_reason(&self, after_turn: usize) -> String {
		if self.remaining() <= 0.0 {
			format!(
				"cost cap: ${:.4} of the ${:.2} cap was reached after turn {after_turn}",
				self.spend(),
				self.seed.max_cost_usd
			)
		} else {
			format!(
				"token cap: {} of the {} tokens the cap allows were used after turn {after_turn}",
				self.tokens(),
				self.seed.max_tokens.unwrap_or_default()
			)
		}
	}

	fn warn(&mut self, sentence: impl Into<String>) {
		self.warnings.push(sentence.into());
	}

	fn emit(&self, event: GameEvent) {
		let _ = self.events.send(event);
	}

	fn stand_in(&mut self, phase: Phase) {
		self.phase = phase;
	}

	fn turns_played(&self) -> usize {
		self.moves
			.iter()
			.map(|play| play.turn as usize)
			.max()
			.unwrap_or(0)
	}

	fn turn_moves(&self, turn: usize) -> Vec<StoredMove> {
		self.moves
			.iter()
			.filter(|play| play.turn == turn as i64)
			.cloned()
			.collect()
	}

	/// `Idle -> Running { turn 1 }`. The methods the scenario names are read first, and so is
	/// every side's model: a game whose side names a method that is not installed, or a model
	/// this game cannot reach, refuses before any row is written.
	async fn begin(&mut self) -> Result<(), String> {
		if self.phase != Phase::Idle {
			return Err("the game has already begun".into());
		}
		// Every side's model is resolved before anything is kept: a side that names a model this
		// game cannot reach stops the game here, rather than being answered by another one.
		self.side_models = side_models(
			&self.seed.scenario,
			&self.seed.model,
			self.seed.on_this_machine,
		)?;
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
					// The resolved id, not the alias the scenario wrote: the row says which
					// model answered the side.
					model: self.side_models[&side.id].as_str(),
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
						model: self.seed.model.as_str(),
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
	async fn play_turn(
		&mut self,
		runner: &impl SideRunner,
		turn: usize,
	) -> Result<(), String> {
		let Phase::Running { turn: standing } = &self.phase else {
			return Ok(());
		};
		if *standing != turn {
			return Ok(());
		}
		let remaining = self.remaining();
		let tokens_left = self.remaining_tokens();
		if remaining <= 0.0 || tokens_left == Some(0) {
			// A cap was reached between tables: the game stops before it spends again.
			self.stop_reason = self.cap_reason(turn.saturating_sub(1));
			self.stand_in(Phase::AfterAction);
			return Ok(());
		}
		let started = match &self.store {
			Some(store) => store.start_turn(self.game_id.unwrap_or(0), turn).await,
			None => Ok(()),
		};
		if let Err(error) = started {
			self.warn(format!(
				"turn {turn} could not be marked in the memory file ({error})"
			));
		}
		// The turn's sides share what the caps have left, so the turn as a whole cannot pass
		// them: a cap is a ceiling, and a four-side turn spends at most what one side was given.
		let side_count = self.seed.scenario.sides.len().max(1);
		let sides = side_count as f64;
		let per_side = (remaining / sides).max(MIN_RUN_BUDGET);
		let per_side_tokens =
			tokens_left.map(|left| (left / side_count as u64).max(MIN_RUN_TOKENS));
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
				SideRun::leaf(
					Cow::Owned(side.id.clone()),
					self.instructions[&side.id].clone(),
					prompt,
					EndTool::Move { tool },
				)
				.with_model(Some(self.side_models[&side.id].clone()))
				.with_cost_cap(Some(per_side))
				.with_token_cap(per_side_tokens),
			));
		}
		let outcomes = join_all(
			runs.iter()
				.map(|(_, _, run)| runner.run_side(run.clone()))
				.collect::<Vec<_>>(),
		)
		.await;
		self.absorb_turn(turn, runs, outcomes).await
	}

	/// Take the turn's outcomes: file the moves, keep the private notes, add up the cost, and
	/// commit the table. `Running -> AwaitingRuling`. A move the store will not take stops the
	/// game: a move with no number is a move no ruling can name.
	async fn absorb_turn(
		&mut self,
		turn: usize,
		runs: Vec<(String, MoveSlot, SideRun)>,
		outcomes: Vec<SideOutcome>,
	) -> Result<(), String> {
		let mut no_moves: Vec<String> = Vec::new();
		let mut turn_moves: Vec<StoredMove> = Vec::new();
		for ((side_id, slot, _), outcome) in runs.into_iter().zip(outcomes) {
			self.add_spend(outcome.spend);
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
					.map_err(|error| {
						format!(
							"the move `{side_id}` filed at turn {turn} could not be written ({error})"
						)
					})?,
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
		Ok(())
	}

	/// Collect rulings for `turn` until nothing is unruled or the referee stops answering.
	/// `AwaitingRuling -> Running { turn + 1 }`, or to `AfterAction` when the turns are out or
	/// the cap is reached. A ruling the store will not take stops the game: the referee's word
	/// is the game's record, and a log that lost it would contradict the table.
	async fn collect_rulings(
		&mut self,
		rulings: &mut mpsc::UnboundedReceiver<ParsedRuling>,
		turn: usize,
	) -> Result<(), String> {
		// The referee answers as the lines come; the table is asked for again by staying here
		// until nothing is unruled or the referee stops answering.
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
			match rulings.recv().await {
				Some(ruling) => self.apply(turn, ruling).await?,
				// The referee stopped answering: what is unruled stays unruled.
				None => break,
			}
		}
		self.emit(GameEvent::Ruled {
			turn,
			moves: self.turn_moves(turn),
		});

		let played_out = turn >= self.seed.scenario.turns;
		let capped = self.remaining() <= 0.0 || self.remaining_tokens() == Some(0);
		let next = if capped {
			self.stop_reason = self.cap_reason(turn);
			Phase::AfterAction
		} else if played_out {
			self.stop_reason = "played out".to_string();
			Phase::AfterAction
		} else {
			Phase::Running { turn: turn + 1 }
		};
		self.stand_in(next);
		Ok(())
	}

	/// Write one ruling into the moves and the store, and tell the listener it landed. A ruling
	/// for a move that does not want one is dropped: the table names the moves that want ruling,
	/// and nothing else takes one.
	async fn apply(&mut self, turn: usize, ruling: ParsedRuling) -> Result<(), String> {
		let Some(play) = self
			.moves
			.iter_mut()
			.find(|play| play.id == ruling.move_id && play.outcome.is_empty())
		else {
			return Ok(());
		};
		play.outcome = ruling.word.name().to_string();
		play.ruling = ruling.reason.clone();
		let (move_id, word, reason) = (play.id, ruling.word, play.ruling.clone());
		if let Some(store) = &self.store {
			store
				.rule_move(move_id, word, &reason)
				.await
				.map_err(|error| {
					format!("the ruling on move #{move_id} could not be written ({error})")
				})?;
		}
		let left = self
			.moves
			.iter()
			.filter(|play| play.turn == turn as i64 && play.outcome.is_empty())
			.count();
		self.emit(GameEvent::RulingTaken {
			turn,
			move_id,
			word,
			reason,
			left,
		});
		Ok(())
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
		if let (Some(store), Some(game_id)) = (self.store.clone(), self.game_id) {
			// The after-action is a leaf of the game and spends against its cap: what the cap has
			// left is what it gets, and a cap with nothing left means none runs.
			let left = self.remaining();
			let tokens_left = self.remaining_tokens();
			if left <= MIN_RUN_BUDGET {
				note = "the cap left nothing for the after-action: it did not run".to_string();
			} else if tokens_left.is_some_and(|left| left < MIN_RUN_TOKENS) {
				note = "the token cap left nothing for the after-action: it did not run"
					.to_string();
			} else {
				match store.game_by_id(game_id).await {
					Ok(Some(row)) => {
						let slot = crate::wargame::tools::AnalysisSlot::default();
						match run_after_action(
							Arc::clone(&store),
							&row,
							slot,
							runner,
							Some(left),
							tokens_left,
						)
						.await
						{
							Ok((_, spend)) => {
								self.add_spend(spend);
								match store.indicators_for_watch(game_id).await {
									Ok(indicators) => {
										for indicator in indicators {
											let named = format!(
												"{} #{id}: {text}",
												self.seed.slug,
												id = game_id,
												text = indicator.text,
											);
											match store
												.add_watch(
													&named,
													WatchKind::Search,
													&indicator.query,
													"",
													self.seed.watch_minutes.max(1) as i64,
												)
												.await
											{
												Ok(Some(_)) => watches += 1,
												Ok(None) => {}
												Err(error) => self.warn(format!(
													"a watch for this game's indicator could not be made ({error})"
												)),
											}
										}
									}
									Err(error) => self.warn(format!(
										"the game's indicators could not be read ({error})"
									)),
								}
							}
							Err(error) => {
								note = format!("the after-action leaf did not run: {error}")
							}
						}
					}
					Ok(None) => {
						note = "the after-action leaf did not run: the game's row is not there"
							.to_string()
					}
					Err(error) => note = format!("the after-action leaf did not run: {error}"),
				}
			}
			self.close_and_write(&store, game_id).await;
		}
		let reason = if self.stop_reason.is_empty() {
			"finished".to_string()
		} else {
			self.stop_reason.clone()
		};
		let mut notes = Vec::new();
		if !note.is_empty() {
			notes.push(note);
		}
		notes.extend(self.warnings.iter().cloned());
		self.stand_in(Phase::Done);
		self.emit(GameEvent::Finished {
			reason,
			note: notes.join(" · "),
			turns_played: self.turns_played(),
			cost_usd: self.spend(),
			tokens_used: self.tokens(),
			cached_tokens: self.seed.ledger.figures().cached_tokens,
			written_to: self.written_to.clone(),
			watches,
		});
	}

	/// Close the game's row at what every leaf of it spent, and write the log with the moves
	/// there are. What a played-out game and a game that broke down both leave behind.
	async fn close_and_write(&mut self, store: &Arc<Store>, game_id: i64) {
		if let Err(error) = store
			.finish_game(game_id, &self.stop_reason, self.spend())
			.await
		{
			self.warn(format!("the game's row could not be closed ({error})"));
		}
		// The row is read again, so the log carries the analysis the leaf wrote.
		match store.game_by_id(game_id).await {
			Ok(Some(row)) => {
				match crate::wargame::log::write_game_file(
					store,
					&row,
					workspace_root().as_path(),
				)
				.await
				{
					Ok(path) => self.written_to = Some(path),
					Err(error) => self.warn(format!("the log could not be written ({error})")),
				}
			}
			Ok(None) => {
				self.warn("the game's row could not be read back, so no log was written")
			}
			Err(error) => self.warn(format!(
				"the game's row could not be read back, so no log was written ({error})"
			)),
		}
	}

	/// A game that cannot go on: it closes the row, writes the log with the moves there are, and
	/// says why it stopped. Without this a broken game would leave its tab waiting at a table
	/// that is never coming.
	async fn fail(&mut self, error: &str) {
		self.stop_reason = format!("stopped: {error}");
		if let (Some(store), Some(game_id)) = (self.store.clone(), self.game_id) {
			self.close_and_write(&store, game_id).await;
		}
		self.stand_in(Phase::Done);
		self.emit(GameEvent::Finished {
			reason: self.stop_reason.clone(),
			note: self.warnings.join(" · "),
			turns_played: self.turns_played(),
			cost_usd: self.spend(),
			tokens_used: self.tokens(),
			cached_tokens: self.seed.ledger.figures().cached_tokens,
			written_to: self.written_to.clone(),
			watches: 0,
		});
	}

	/// Walk the machine to `Done`, or to the error that stopped it.
	async fn walk(
		&mut self,
		runner: &impl SideRunner,
		rulings: &mut mpsc::UnboundedReceiver<ParsedRuling>,
	) -> Result<(), String> {
		self.begin().await?;
		loop {
			match self.phase.clone() {
				Phase::Idle => return Err("the game never began".into()),
				Phase::Running { turn } => self.play_turn(runner, turn).await?,
				Phase::AwaitingRuling { turn } => self.collect_rulings(rulings, turn).await?,
				Phase::AfterAction => self.finish(runner).await,
				Phase::Done => break,
			}
		}
		Ok(())
	}
}

/// Drive the whole machine to `Done` with the runner and the referee's rulings given: a game
/// takes already-parsed lines from `rulings` at each table, until every move there has its
/// ruling or the referee stops sending them. The TUI starts it through
/// [`super::spawn_game_with`]; a test drives a whole game by calling it directly. A game that
/// cannot go on closes itself and says why before the error comes back.
pub(crate) async fn play(
	seed: GameSeed,
	store: Option<Arc<Store>>,
	runner: impl SideRunner,
	mut rulings: mpsc::UnboundedReceiver<ParsedRuling>,
	events: mpsc::UnboundedSender<GameEvent>,
) -> Result<(), String> {
	let mut game = Engine::new(seed, store, events);
	match game.walk(&runner, &mut rulings).await {
		Ok(()) => Ok(()),
		Err(error) => {
			game.fail(&error).await;
			Err(error)
		}
	}
}
