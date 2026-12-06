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

use crate::loop_v1::{dotenv::Env, memory::open_store};

use super::engine::{GameEvent, GameHandle, GameSummary, RealRunner, rule_the_table};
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
	pub(crate) join: tokio::task::JoinHandle<Result<GameSummary, String>>,
	pub(crate) scenario: Scenario,
	pub(crate) slug: String,
	pub(crate) game_id: Option<i64>,
	/// The cap the game was started under, in dollars.
	pub(crate) cap: f64,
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

/// Put a game in its tab, and start the forwarder that turns the machine's events into notices.
/// Whatever stood in the tab before is replaced.
pub(crate) fn install(session: u64, game: TabGame) {
	let mut events = game
		.handle
		.subscribe()
		.expect("one listener reads a game's events");
	games().insert(session, game);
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
			.then(|| crate::loop_v1::tui::game::ruling_hint(game.unruled))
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
	let Some((scenario, handle, left)) = with_game(session, |game| {
		if !game.auto || !game.awaiting || !game.running {
			return None;
		}
		let remaining = (game.cap - game.handle.spent_usd()).max(0.01);
		Some((game.scenario.clone(), game.handle.clone(), Some(remaining)))
	})
	.flatten() else {
		return false;
	};
	let Some(env) = env() else {
		auto_off(
			session,
			"the white cell cannot run: the configuration this session started with is gone"
				.to_string(),
		);
		return true;
	};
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
		if let Err(sentence) =
			rule_the_table(&scenario, &moves, pending, &handle, &runner, left).await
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
			slug: game.slug.clone(),
			game_id: game.game_id,
			spent: game.handle.spent_usd(),
		}
	})
}

/// What `/game end` needs to close a game out in the memory file.
pub(crate) struct EndedGame {
	pub(crate) slug: String,
	pub(crate) game_id: Option<i64>,
	pub(crate) spent: f64,
}

#[cfg(test)]
mod tests {
	use super::*;
	use std::sync::Arc;
	use std::sync::Mutex as StdMutex;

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

	/// A game that never asks for a move: the task stands waiting for a ruling that never comes,
	/// harmless, until the test ends and drops it.
	fn idle_game() -> TabGame {
		struct Inert;
		impl crate::loop_v1::wargame::engine::side::SideRunner for Inert {
			async fn run_side(
				&self,
				_run: crate::loop_v1::wargame::engine::side::SideRun,
			) -> crate::loop_v1::wargame::engine::side::SideOutcome {
				crate::loop_v1::wargame::engine::side::SideOutcome::default()
			}
		}
		let played_scenario = scenario();
		let (handle, join) = super::super::engine::spawn_game_with(
			super::super::engine::machine::GameSeed {
				scenario: played_scenario.clone(),
				slug: "test".into(),
				max_cost_usd: 1.0,
				spent: Arc::new(StdMutex::new(0.0)),
				watch_minutes: 15,
			},
			None,
			Inert,
			None,
		);
		TabGame {
			handle,
			join,
			scenario: played_scenario,
			slug: "test".into(),
			game_id: None,
			cap: 1.0,
			auto: false,
			awaiting: false,
			unruled: 0,
			running: true,
		}
	}

	#[tokio::test]
	async fn a_second_game_is_refused_while_one_runs_and_taken_after_it_ends() {
		install(41, idle_game());
		assert!(running_in(41));
		with_game(41, |game| game.running = false);
		assert!(!running_in(41));
		// The finished entry is replaced by the next game the tab starts.
		install(41, idle_game());
		assert!(running_in(41));
	}

	#[tokio::test]
	async fn the_events_move_the_tab_between_waiting_and_satisfied() {
		install(42, idle_game());
		note_event(
			42,
			&GameEvent::AwaitingRuling {
				turn: 1,
				moves: Vec::new(),
				unruled: vec![1, 2],
			},
		);
		assert!(hint_for(42).is_some(), "a waiting table shows its hint");
		note_event(
			42,
			&GameEvent::Ruled {
				turn: 1,
				moves: Vec::new(),
			},
		);
		assert!(hint_for(42).is_none(), "a ruled table stands the hint down");
		note_event(
			42,
			&GameEvent::Finished {
				reason: "played out".into(),
				note: String::new(),
				turns_played: 2,
				cost_usd: 0.4,
				written_to: None,
				watches: 0,
			},
		);
		assert!(!running_in(42));
		assert!(hint_for(42).is_none());
	}

	#[test]
	fn a_tab_without_a_game_has_no_hint_and_no_end() {
		assert!(hint_for(999).is_none());
		assert!(end(999).is_none());
		assert!(!running_in(999));
	}

	#[tokio::test]
	async fn auto_that_has_no_table_to_take_stays_hands_off() {
		install(43, idle_game());
		// `auto` off, or a game not waiting: nothing is taken, and nothing turns itself off.
		assert!(!spawn_auto(43));
		with_game(43, |game| {
			game.auto = true;
			game.awaiting = false;
		});
		assert!(!spawn_auto(43));
		with_game(43, |game| game.awaiting = true);
		// Now it would run; without the boot configuration the white cell says so and stands down.
		assert!(spawn_auto(43));
		with_game(43, |game| assert!(!game.auto));
	}

	#[tokio::test]
	async fn ending_a_game_stands_it_down_and_names_what_is_kept() {
		let mut game = idle_game();
		game.game_id = Some(7);
		install(44, game);
		let ended = end(44).expect("the tab's game");
		assert_eq!(ended.game_id, Some(7));
		assert_eq!(ended.slug, "test");
		assert!(!running_in(44));
		assert!(hint_for(44).is_none());
	}
}
