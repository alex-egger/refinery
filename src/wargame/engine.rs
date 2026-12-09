//! The game's loop: `Idle -> Running(turn n) -> AwaitingRuling -> ... -> AfterAction -> Done`.
//!
//! Each turn runs the sides in parallel, and a side's one way to end its turn is its `make_move`
//! tool. The referee rules the committed table with `<n> ok|part|fail - reason`, one a line; the
//! machine keeps taking lines at a table until every move there has its ruling, and leaves what
//! is still unruled when the referee stops sending them. The rulings arrive on a channel of
//! already-parsed lines, which the TUI's [`GameHandle`] feeds. The machine itself never talks to
//! a model: it drives a [`SideRunner`], and the real runner behind it is a briefed run.
//!
//! One concern a file: the seam here — the handle the TUI holds, and the tasks that start
//! a game — the referee under [`ruling`], a side's run under [`side`], the machine and its
//! loop under [`machine`], the after-action leaf under [`after_action`], the white cell under
//! [`white_cell`], the check a game makes of its models before its first turn under [`probe`],
//! and the tests beside them under `tests`.

use std::sync::{Arc, Mutex};

use tokio::sync::mpsc;

use crate::{
	dotenv::Env,
	memory::Store,
	session::{SessionScope, spawn_with_session_scope},
};

mod after_action;
pub(crate) mod machine;
mod probe;
pub(crate) mod ruling;
pub(crate) mod side;
#[cfg(test)]
mod tests;
mod white_cell;

use machine::play;
pub(crate) use machine::{GameEvent, GameSeed};
pub(crate) use probe::probe_models;
use ruling::{ParsedRuling, parse_rulings};
pub(crate) use side::{RealRunner, SideRunner, Spend};
pub(crate) use white_cell::rule_the_table;

/// The most turns of run one side gets. A side that argues this long is not playing a move.
const SIDE_MAX_TURNS: usize = 30;
/// What a side may read into its context, as any read-only leaf.
const SIDE_MAX_TOKENS: u64 = 250_000;
/// The least a run is given to spend, so a turn with almost nothing left still runs its sides
/// and says what they did, rather than refusing them a penny and losing the turn.
pub(crate) const MIN_RUN_BUDGET: f64 = 0.01;
/// The least a run is given to read and write, for the same reason: a turn with a handful of
/// tokens left still plays and says what it did.
pub(crate) const MIN_RUN_TOKENS: u64 = 2_000;

/// What every leaf of a game has spent so far, in one cell: the dollars a priced provider
/// reported, the tokens any provider counted, and the tokens its prompt cache served. The caps
/// and the close line read the same figures the leaves wrote, so a game on a server that prices
/// nothing is still bounded — by its tokens.
#[derive(Clone, Default)]
pub(crate) struct Ledger(Arc<Mutex<Figures>>);

/// The figures a [`Ledger`] holds.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct Figures {
	pub(crate) cost_usd: f64,
	pub(crate) tokens: u64,
	pub(crate) cached_tokens: u64,
}

impl Ledger {
	/// Add what one run spent. A cost that is not a finite number of dollars is not added, and a
	/// provider that reported no tokens adds none.
	pub(crate) fn add(&self, spend: Spend) {
		let mut figures = self.0.lock().unwrap_or_else(|error| error.into_inner());
		if spend.cost_usd.is_finite() && spend.cost_usd > 0.0 {
			figures.cost_usd += spend.cost_usd;
		}
		figures.tokens = figures.tokens.saturating_add(spend.tokens);
		figures.cached_tokens = figures.cached_tokens.saturating_add(spend.cached_tokens);
	}

	/// The figures as they stand.
	pub(crate) fn figures(&self) -> Figures {
		*self.0.lock().unwrap_or_else(|error| error.into_inner())
	}
}

/// What the TUI holds: the events to await, and where the referee's lines go.
#[derive(Clone)]
pub(crate) struct GameHandle {
	/// The game's events, taken once. A channel and not a snapshot, so a listener reads every
	/// table in the order it was sent, and none is coalesced away.
	events: Arc<Mutex<Option<mpsc::UnboundedReceiver<GameEvent>>>>,
	rulings: mpsc::UnboundedSender<ParsedRuling>,
	/// What the game's runs have spent so far, shared with the machine as it plays and with
	/// every leaf that spends beside it.
	ledger: Ledger,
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

	/// What the game's runs have spent so far, as every leaf of the game has recorded it.
	pub(crate) fn spent_usd(&self) -> f64 {
		self.ledger.figures().cost_usd
	}

	/// The tokens the game's runs have read and written so far.
	pub(crate) fn tokens_used(&self) -> u64 {
		self.ledger.figures().tokens
	}

	/// How many of those tokens the provider's prompt cache served. For the tests that read a
	/// game's figures as it plays, and print them a turn at a time.
	#[cfg(test)]
	pub(crate) fn cached_tokens_used(&self) -> u64 {
		self.ledger.figures().cached_tokens
	}

	/// Record what a leaf outside the machine spent — the white cell's runs. The game's own
	/// figures, and so its caps, count every leaf of it and not the sides alone.
	pub(crate) fn add_spend(&self, spend: Spend) {
		self.ledger.add(spend);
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
) -> (GameHandle, tokio::task::JoinHandle<Result<(), String>>) {
	spawn_game_with(seed, store, RealRunner { env }, scope)
}

/// [`spawn_game`] with the runner named, so a test plays a whole game through the handle
/// without a provider behind it.
pub(crate) fn spawn_game_with<R: SideRunner>(
	seed: GameSeed,
	store: Option<Arc<Store>>,
	runner: R,
	scope: Option<SessionScope>,
) -> (GameHandle, tokio::task::JoinHandle<Result<(), String>>) {
	let (events_tx, events) = mpsc::unbounded_channel();
	let (rulings_tx, rulings_rx) = mpsc::unbounded_channel();
	let ledger = seed.ledger.clone();
	let run = async move { play(seed, store, runner, rulings_rx, events_tx).await };
	let join = match scope {
		Some(scope) => spawn_with_session_scope(scope, run),
		None => tokio::spawn(run),
	};
	(
		GameHandle {
			events: Arc::new(Mutex::new(Some(events))),
			rulings: rulings_tx,
			ledger,
		},
		join,
	)
}
