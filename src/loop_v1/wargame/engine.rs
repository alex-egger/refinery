//! The game's loop: `Idle -> Running(turn n) -> AwaitingRuling -> ... -> AfterAction -> Done`.
//!
//! Each turn runs the sides in parallel, and a side's one way to end its turn is its `make_move`
//! tool. The referee rules the committed table with `<n> ok|part|fail - reason`, one a line; an
//! unruled move is asked for again. Two referees are built in: a closure, which is the headless
//! way and how the tests drive the machine, and a channel of already-parsed rulings, which is
//! what the TUI's [`GameHandle`] feeds. The machine itself never talks to a model: it drives a
//! [`SideRunner`], and the real runner behind it is a briefed run.
//!
//! One concern a file: the seam here — the handle the TUI holds, and the tasks that start
//! a game — the referee under [`ruling`], a side's run under [`side`], the machine and its
//! loop under [`machine`], the after-action leaf under [`after_action`], and the tests
//! beside them under `tests`.

use std::sync::Arc;

use tokio::sync::{mpsc, watch};

use crate::loop_v1::{
	dotenv::Env,
	memory::Store,
	session::{SessionScope, spawn_with_session_scope},
};

mod after_action;
mod machine;
mod ruling;
mod side;
#[cfg(test)]
mod tests;

use machine::{GameEvent, GameSeed, GameSummary, play};
use ruling::{ParsedRuling, Referee, parse_rulings};
use side::{RealRunner, SideRunner};

/// The most turns of run one side gets. A side that argues this long is not playing a move.
const SIDE_MAX_TURNS: usize = 30;
/// What a side may read into its context, as any read-only leaf.
const SIDE_MAX_TOKENS: u64 = 250_000;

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
