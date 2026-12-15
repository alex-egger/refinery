//! When to ask again for the conversations saved for this workspace.

use std::time::{Duration, Instant};

use futures_channel::mpsc::UnboundedSender;
use refinery_memory::Listed;

use crate::link::{Saved, ToWindow};

/// How long to wait before the list is asked for again while nothing happens.
pub const AGAIN: Duration = Duration::from_secs(10);

/// How long after a turn ends to ask for the list. The tab's conversation is written to the file
/// as the turn ends, in a task of its own, and an ask on the very frame of the end is there
/// before the write is: it would come back without the conversation, or with the turn it had
/// before.
pub const SOON: Duration = Duration::from_millis(400);

/// How many conversations the list holds.
pub const LIMIT: usize = 40;

/// Why a frame asks for the list.
#[derive(Debug, PartialEq, Eq)]
enum Why {
	/// No ask has gone out yet.
	First,
	/// The frame before this one had a turn running, and this one has not.
	TurnEnded,
	/// Nothing has been asked for [`AGAIN`], and no turn is running.
	Idle,
}

/// The list's clock: it says when it is time to ask the store again.
#[derive(Debug, Default)]
pub struct Recents {
	/// The frame the last ask went out on, when one has gone out at all.
	last_asked: Option<Instant>,
	/// Whether the frame before this one had a turn running: the end of a turn is worth an
	/// ask of its own, whatever the clock says.
	was_running: bool,
}

impl Recents {
	pub fn new() -> Self {
		Self::default()
	}

	/// Why this frame is one to ask on, when it is one. The instant comes in from the caller, so
	/// the tests move the clock instead of sleeping.
	fn due(&mut self, now: Instant, turn_running: bool) -> Option<Why> {
		let ended = self.was_running && !turn_running;
		let idle_long = !turn_running
			&& self
				.last_asked
				.is_some_and(|asked| now.saturating_duration_since(asked) >= AGAIN);
		let why = if self.last_asked.is_none() {
			Some(Why::First)
		} else if ended {
			Some(Why::TurnEnded)
		} else if idle_long {
			Some(Why::Idle)
		} else {
			None
		};
		// The memory of the turn moves with every frame, asked or not: only the frame right
		// after a running one counts as a turn's end.
		self.was_running = turn_running;
		if why.is_some() {
			self.last_asked = Some(now);
		}
		why
	}

	/// Ask the store for the conversations, when it is time: on the first frame, [`SOON`] after a
	/// turn ends, and then every [`AGAIN`] while the session is idle. A running turn keeps the
	/// clock quiet otherwise. The ask runs as a task on the loop's own runtime, so the frame
	/// never waits for the store; when there is no runtime, or no store, or the store refuses,
	/// nothing is sent and nothing is treated as an error.
	pub fn refresh(&mut self, told: &[UnboundedSender<ToWindow>], turn_running: bool) {
		let Some(why) = self.due(Instant::now(), turn_running) else {
			return;
		};
		let Ok(handle) = tokio::runtime::Handle::try_current() else {
			return;
		};
		let told = told.to_vec();
		let after_a_turn = why == Why::TurnEnded;
		handle.spawn(async move {
			if after_a_turn {
				// The conversation that has just ended is still on its way into the file.
				tokio::time::sleep(SOON).await;
			}
			let Some(store) = refinery_memory::open_store() else {
				return;
			};
			let Ok(listed) = store.conversations(LIMIT).await else {
				return;
			};
			let saved: Vec<Saved> = listed.iter().map(Saved::of).collect();
			for sender in &told {
				// A window that has gone away takes nothing more; the rest still do.
				let _ = sender.unbounded_send(ToWindow::Recents(saved.clone()));
			}
		});
	}
}

impl Saved {
	/// The store's row of a conversation, as the window's list holds it: the same fields,
	/// copied.
	pub fn of(listed: &Listed) -> Self {
		Self {
			id: listed.id,
			title: listed.title.clone(),
			mode: listed.mode.clone(),
			turns: listed.turns,
			tokens: listed.tokens,
			cost_usd: listed.cost_usd,
			updated_at: listed.updated_at.clone(),
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_first_frame_is_due_whether_a_turn_runs_or_not() {
		let mut with_a_turn = Recents::new();
		assert_eq!(with_a_turn.due(Instant::now(), true), Some(Why::First));
		let mut without_one = Recents::new();
		assert_eq!(without_one.due(Instant::now(), false), Some(Why::First));
	}

	#[test]
	fn a_running_turn_is_asked_about_no_more_right_after_an_ask() {
		let mut clock = Recents::new();
		let at = Instant::now();
		assert_eq!(
			clock.due(at, true),
			Some(Why::First),
			"the first frame asks"
		);
		assert_eq!(clock.due(at + Duration::from_millis(100), true), None);
		// A turn keeps the clock quiet even once the whole wait has gone by.
		assert_eq!(clock.due(at + AGAIN, true), None);
	}

	#[test]
	fn a_turn_that_ends_asks_on_the_next_frame_even_directly_after_an_ask() {
		let mut clock = Recents::new();
		let at = Instant::now();
		assert_eq!(
			clock.due(at, true),
			Some(Why::First),
			"the first frame asks"
		);
		assert_eq!(
			clock.due(at, false),
			Some(Why::TurnEnded),
			"the turn's end asks"
		);
		// The turn's end was the last ask, so the frame after it waits.
		assert_eq!(clock.due(at + Duration::from_millis(1), false), None);
	}

	#[test]
	fn a_turn_running_on_the_first_frame_is_asked_about_again_when_it_ends() {
		let mut clock = Recents::new();
		let at = Instant::now();
		assert_eq!(clock.due(at, true), Some(Why::First));
		// Short of AGAIN, so only the turn's end can be the reason.
		assert_eq!(
			clock.due(at + Duration::from_secs(2), false),
			Some(Why::TurnEnded)
		);
	}

	#[test]
	fn an_idle_session_is_due_again_once_again_has_passed_and_not_before() {
		let mut clock = Recents::new();
		let at = Instant::now();
		assert_eq!(
			clock.due(at, false),
			Some(Why::First),
			"the first frame asks"
		);
		assert_eq!(
			clock.due(at + AGAIN - Duration::from_millis(1), false),
			None
		);
		assert_eq!(clock.due(at + AGAIN, false), Some(Why::Idle));
		// The clock starts over from the ask it just made.
		assert_eq!(
			clock.due(at + AGAIN + Duration::from_millis(1), false),
			None
		);
	}

	#[test]
	fn a_saved_row_copies_every_field_of_a_listed_one() {
		let listed = refinery_memory::Listed {
			id: 7,
			title: "find the bug".to_string(),
			mode: "build".to_string(),
			turns: 3,
			tokens: 4211,
			cost_usd: 0.0125,
			updated_at: "2026-12-14T09:00:00Z".to_string(),
		};
		let saved = Saved::of(&listed);
		assert_eq!(saved.id, listed.id);
		assert_eq!(saved.title, listed.title);
		assert_eq!(saved.mode, listed.mode);
		assert_eq!(saved.turns, listed.turns);
		assert_eq!(saved.tokens, listed.tokens);
		assert_eq!(saved.cost_usd, listed.cost_usd);
		assert_eq!(saved.updated_at, listed.updated_at);
	}

	#[test]
	fn a_frame_without_a_runtime_sends_nothing_and_does_not_panic() {
		let (told, mut read) = futures_channel::mpsc::unbounded::<ToWindow>();
		let mut clock = Recents::new();
		// The test's thread has no runtime, so the ask cannot even start. The sender stays
		// alive for the whole test, so an empty channel says the ask sent nothing, not that
		// the window is gone.
		clock.refresh(std::slice::from_ref(&told), false);
		assert!(matches!(
			read.try_recv(),
			Err(futures_channel::mpsc::TryRecvError::Empty)
		));
	}
}
