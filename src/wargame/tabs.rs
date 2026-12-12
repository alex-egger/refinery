//! The games running in tabs: one entry per interactive tab that holds a game, the notices the
//! TUI's loop waits on, and the white cell a tab's `auto` asks to rule a table.
//!
//! The entry is keyed by the tab's session id, as the delegate's records are: a game belongs to
//! the tab that started it, its events are routed back to that tab alone, and a second game is
//! refused while the first still runs there. A finished game's entry stays, so `/game log` and
//! `/game export` keep working after the last turn; the next `/wargame` in the tab takes its
//! place.

use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard, OnceLock};
use tokio::sync::mpsc;

use crate::{dotenv::Env, memory::open_store};

use super::engine::{GameEvent, GameHandle, MIN_RUN_TOKENS, RealRunner, rule_the_table};
use super::scenario::Scenario;

/// The games, by the tab that started them.
static GAMES: Mutex<BTreeMap<u64, TabGame>> = Mutex::new(BTreeMap::new());

/// The configuration the loop runs under, read once at boot: what a game costs by default and
/// what the white cell runs on.
static ENV: OnceLock<Env> = OnceLock::new();

/// The channel every tab's game notices take. The loop takes the receiver once; a later caller
/// gets a channel of its own that nothing sends on.
static NOTICE_TX: OnceLock<mpsc::UnboundedSender<TabNotice>> = OnceLock::new();
static NOTICE_RX: Mutex<Option<mpsc::UnboundedReceiver<TabNotice>>> = Mutex::new(None);

/// One tab's game: the seam to rule it, the task playing it, and what the `/game` verbs need.
pub(crate) struct TabGame {
	pub(crate) handle: GameHandle,
	pub(crate) join: tokio::task::JoinHandle<Result<(), String>>,
	pub(crate) scenario: Scenario,
	pub(crate) game_id: Option<i64>,
	/// The cap the game was started under, in dollars.
	pub(crate) cap: f64,
	/// The cap the game was started under, in tokens, when it has one.
	pub(crate) token_cap: Option<u64>,
	/// The configuration the game runs under: what answers every leaf of it, and where. A game
	/// asked to run on the model on this machine carries that here, so the white cell rules on
	/// the same side of the wall as the sides do.
	pub(crate) env: Env,
	/// Whether the white cell rules each table from here on.
	pub(crate) auto: bool,
	/// Whether the game stands at a table that still wants a ruling.
	pub(crate) awaiting: bool,
	/// How many rulings the table in hand still wants.
	pub(crate) unruled: usize,
	/// Whether the machine is still playing. `false` once it has finished or been ended.
	pub(crate) running: bool,
}

/// What reaches the TUI's loop from a tab's game: an event of the machine's, or a sentence
/// saying the white cell gave a table back.
#[derive(Debug, Clone)]
pub(crate) struct TabNotice {
	pub(crate) session: u64,
	pub(crate) kind: NoticeKind,
}

#[derive(Debug, Clone)]
pub(crate) enum NoticeKind {
	Event(GameEvent),
	/// The white cell gave up on the table; `auto` is off and the user rules it.
	AutoOff(String),
}

/// The receiver of every tab's game notices, for the loop's one `select!` arm.
pub(crate) fn subscribe() -> mpsc::UnboundedReceiver<TabNotice> {
	if let Some(rx) = notice_rx().take() {
		return rx;
	}
	let (tx, rx) = mpsc::unbounded_channel();
	let _ = NOTICE_TX.set(tx);
	rx
}

fn notice_rx() -> MutexGuard<'static, Option<mpsc::UnboundedReceiver<TabNotice>>> {
	NOTICE_RX.lock().unwrap_or_else(|error| error.into_inner())
}

/// Record the configuration the loop booted with, once. Later calls keep the first.
pub(crate) fn install_env(env: Env) {
	let _ = ENV.set(env);
}

/// The configuration, for starting a game and for running its white cell.
pub(crate) fn env() -> Option<Env> {
	ENV.get().cloned()
}

/// What a game costs by default, as the configuration set it: the cap a scenario may overrule.
pub(crate) fn default_cap() -> f64 {
	env().map(|env| env.wargame.max_cost_usd).unwrap_or(1.0)
}

/// What a game may read and write by default, as the configuration set it: the token cap a
/// scenario may overrule. `None` leaves a game bounded by its turns and its dollars alone.
pub(crate) fn default_token_cap() -> Option<u64> {
	env().and_then(|env| env.wargame.max_tokens)
}

/// Put a game in its tab, and start the forwarder that turns the machine's events into notices.
/// Whatever stood in the tab before is replaced.
pub(crate) fn install(session: u64, game: TabGame) {
	let events = game.handle.subscribe();
	games().insert(session, game);
	// Another listener already holds this game's events: the game still plays in its tab, its
	// notices just do not reach the transcript.
	let Some(mut events) = events else {
		return;
	};
	tokio::spawn(async move {
		while let Some(event) = events.recv().await {
			note_event(session, &event);
			let Some(tx) = NOTICE_TX.get() else {
				break;
			};
			if tx
				.send(TabNotice {
					session,
					kind: NoticeKind::Event(event.clone()),
				})
				.is_err()
			{
				break;
			}
			if matches!(event, GameEvent::Finished { .. }) {
				break;
			}
		}
	});
}

fn games() -> MutexGuard<'static, BTreeMap<u64, TabGame>> {
	GAMES.lock().unwrap_or_else(|error| error.into_inner())
}

/// Read or change one tab's game. `None` when the tab holds no game.
pub(crate) fn with_game<R>(session: u64, read: impl FnOnce(&mut TabGame) -> R) -> Option<R> {
	games().get_mut(&session).map(read)
}

/// Whether a game still runs in the tab, so a second one is refused there.
pub(crate) fn running_in(session: u64) -> bool {
	with_game(session, |game| game.running).unwrap_or(false)
}

/// The hint the composer's line carries for a tab whose game waits on a ruling, or `None`.
pub(crate) fn hint_for(session: u64) -> Option<String> {
	with_game(session, |game| {
		game.awaiting
			.then(|| crate::tui::game::ruling_hint(game.unruled))
	})
	.unwrap_or(None)
}

/// Fold one event of the machine into the tab's entry: where the game stands, and what it is
/// waiting on.
pub(crate) fn note_event(session: u64, event: &GameEvent) {
	with_game(session, |game| match event {
		GameEvent::Started { game_id, .. } => {
			game.game_id = *game_id;
			game.running = true;
			game.awaiting = false;
			game.unruled = 0;
		}
		GameEvent::MovesTable { .. } => {
			game.awaiting = false;
			game.unruled = 0;
		}
		GameEvent::AwaitingRuling { unruled, .. } => {
			game.awaiting = !unruled.is_empty();
			game.unruled = unruled.len();
		}
		GameEvent::RulingTaken { left, .. } => {
			// A ruling landed: the hint and the composer's line follow the table as it fills in,
			// so a referee is asked again only for what is left.
			game.awaiting = *left > 0;
			game.unruled = *left;
		}
		GameEvent::Ruled { moves, .. } => {
			let left = moves.iter().filter(|play| play.outcome.is_empty()).count();
			game.awaiting = left > 0;
			game.unruled = left;
		}
		GameEvent::Finished { .. } => {
			game.running = false;
			game.awaiting = false;
			game.unruled = 0;
		}
	});
}

/// Ask the white cell to rule the table the tab's game stands at, when `auto` is on and a table
/// waits. The rulings go to the game through its handle; a twice-short run turns `auto` off and
/// says why. `false` when there was nothing for it to take.
pub(crate) fn spawn_auto(session: u64) -> bool {
	let Some((scenario, handle, left, tokens_left)) = with_game(session, |game| {
		if !game.auto || !game.awaiting || !game.running {
			return None;
		}
		let remaining = (game.cap - game.handle.spent_usd()).max(0.01);
		// What the token cap has left, when the game has one: the white cell is a leaf of the
		// game and reads against its caps like any side.
		let tokens_left = game.token_cap.map(|cap| {
			cap.saturating_sub(game.handle.tokens_used())
				.max(MIN_RUN_TOKENS)
		});
		Some((
			game.scenario.clone(),
			game.handle.clone(),
			Some(remaining),
			tokens_left,
		))
	})
	.flatten() else {
		return false;
	};
	let Some(session_env) = env() else {
		auto_off(
			session,
			"the white cell cannot run: the configuration this session started with is gone"
				.to_string(),
		);
		return true;
	};
	// The white cell is a leaf of the game: it is answered where the game is answered.
	let env = with_game(session, |game| game.env.clone()).unwrap_or(session_env);
	let game_id = with_game(session, |game| game.game_id).flatten();
	tokio::spawn(async move {
		let Some(store) = open_store() else {
			auto_off(
				session,
				"the memory file is closed, so the white cell cannot read the table: rule the \
				 moves yourself"
					.to_string(),
			);
			return;
		};
		let Some(game_id) = game_id else {
			auto_off(
				session,
				"the game's row is not in the memory file, so the white cell has no table to \
				 read: rule the moves yourself"
					.to_string(),
			);
			return;
		};
		let moves = store.game_moves(game_id).await.unwrap_or_default();
		let turn = moves.iter().map(|play| play.turn).max().unwrap_or(0);
		let pending: Vec<i64> = moves
			.iter()
			.filter(|play| play.turn == turn && play.outcome.is_empty())
			.map(|play| play.id)
			.collect();
		let runner = RealRunner { env };
		if let Err(sentence) = rule_the_table(
			&scenario,
			&moves,
			pending,
			&handle,
			&runner,
			left,
			tokens_left,
		)
		.await
		{
			auto_off(session, sentence);
		}
	});
	true
}

/// Turn `auto` off for a tab, and say why on its notice line.
fn auto_off(session: u64, reason: String) {
	with_game(session, |game| game.auto = false);
	if let Some(tx) = NOTICE_TX.get() {
		let _ = tx.send(TabNotice {
			session,
			kind: NoticeKind::AutoOff(reason),
		});
	}
}

/// End a tab's game where it stands: the machine's task is cancelled, the entry is marked ended,
/// and what the caller needs to close the log comes back.
pub(crate) fn end(session: u64) -> Option<EndedGame> {
	with_game(session, |game| {
		if game.running {
			game.join.abort();
			game.running = false;
			game.awaiting = false;
			game.auto = false;
			game.unruled = 0;
		}
		EndedGame {
			game_id: game.game_id,
			spent: game.handle.spent_usd(),
		}
	})
}

/// What `/game end` needs to close a game out in the memory file.
pub(crate) struct EndedGame {
	pub(crate) game_id: Option<i64>,
	pub(crate) spent: f64,
}

#[cfg(test)]
mod tests;
