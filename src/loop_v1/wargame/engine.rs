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
//! loop under [`machine`], the after-action leaf under [`after_action`], the white cell under
//! [`white_cell`], and the tests beside them under `tests`.

use std::sync::{Arc, Mutex};

use tokio::sync::mpsc;

use crate::loop_v1::{
	dotenv::Env,
	memory::Store,
	session::{SessionScope, spawn_with_session_scope},
};

mod after_action;
pub(crate) mod machine;
pub(crate) mod ruling;
pub(crate) mod side;
#[cfg(test)]
mod tests;
mod white_cell;

use machine::play;
pub(crate) use machine::{GameEvent, GameSeed, GameSummary};
use ruling::{ParsedRuling, Referee, parse_rulings};
pub(crate) use side::{RealRunner, SideRunner};
pub(crate) use white_cell::rule_the_table;

/// The most turns of run one side gets. A side that argues this long is not playing a move.
const SIDE_MAX_TURNS: usize = 30;
/// What a side may read into its context, as any read-only leaf.
const SIDE_MAX_TOKENS: u64 = 250_000;

/// What the TUI holds: the events to await, and where the referee's lines go.
#[derive(Clone)]
pub(crate) struct GameHandle {
	/// The game's events, taken once. A channel and not a snapshot, so a listener reads every
	/// table in the order it was sent, and none is coalesced away.
	events: Arc<Mutex<Option<mpsc::UnboundedReceiver<GameEvent>>>>,
	rulings: mpsc::UnboundedSender<ParsedRuling>,
	/// What the game's runs have spent so far, shared with the machine as it plays.
	spent: Arc<Mutex<f64>>,
}

impl GameHandle {
	/// The receiver of the game's events, in the order the machine sent them. A second call
	/// finds it taken: one listener reads a game.
	pub(crate) fn subscribe(&self) -> Option<mpsc::UnboundedReceiver<GameEvent>> {
		self.events
			.lock()
			.unwrap_or_else(|error| error.into_inner())
			.take()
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

	/// Hand in rulings that are already parsed — the white cell's. A ruling for a move that does
	/// not want one is dropped by the machine, which is what keeps a late word harmless.
	pub(crate) fn submit_ruling_list(&self, rulings: &[ParsedRuling]) {
		for ruling in rulings {
			let _ = self.rulings.send(ruling.clone());
		}
	}

	/// What the game's runs have spent so far, as the machine has recorded it.
	pub(crate) fn spent_usd(&self) -> f64 {
		*self.spent.lock().unwrap_or_else(|error| error.into_inner())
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
	let (events_tx, events) = mpsc::unbounded_channel();
	let (rulings_tx, rulings_rx) = mpsc::unbounded_channel();
	let spent = seed.spent.clone();
	let run =
		async move { play(seed, store, runner, Referee::Lines(rulings_rx), events_tx).await };
	let join = match scope {
		Some(scope) => spawn_with_session_scope(scope, run),
		None => tokio::spawn(run),
	};
	(
		GameHandle {
			events: Arc::new(Mutex::new(Some(events))),
			rulings: rulings_tx,
			spent,
		},
		join,
	)
}
