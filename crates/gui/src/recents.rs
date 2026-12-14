//! When to ask again for the conversations saved for this workspace.

use std::time::{Duration, Instant};

use futures_channel::mpsc::UnboundedSender;
use refinery_memory::Listed;

use crate::link::{Saved, ToWindow};

/// How long to wait before the list is asked for again while nothing happens.
pub const AGAIN: Duration = Duration::from_secs(10);

/// How many conversations the list holds.
pub const LIMIT: usize = 40;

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

	/// Whether this frame is one to ask on. The instant comes in from the caller, so the
	/// tests move the clock instead of sleeping.
	fn due(&mut self, now: Instant, turn_running: bool) -> bool {
		let ended = self.was_running && !turn_running;
		let idle_long = !turn_running
			&& self
				.last_asked
				.is_some_and(|asked| now.saturating_duration_since(asked) >= AGAIN);
		let due = self.last_asked.is_none() || ended || idle_long;
		// The memory of the turn moves with every frame, asked or not: only the frame right
		// after a running one counts as a turn's end.
		self.was_running = turn_running;
		if due {
			self.last_asked = Some(now);
		}
		due
	}

	/// Ask the store for the conversations, when it is time: on the first frame, after a turn
	/// ends, and then every [`AGAIN`] while the session is idle. A running turn keeps the
	/// clock quiet otherwise. The ask runs as a task on the loop's own runtime, so the frame
	/// never waits for the store; when there is no runtime, or no store, or the store
	/// refuses, nothing is sent and nothing is treated as an error.
	pub fn refresh(&mut self, told: &[UnboundedSender<ToWindow>], turn_running: bool) {
		if !self.due(Instant::now(), turn_running) {
			return;
		}
		let Ok(handle) = tokio::runtime::Handle::try_current() else {
			return;
		};
		let told = told.to_vec();
		handle.spawn(async move {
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
		assert!(with_a_turn.due(Instant::now(), true));
		let mut without_one = Recents::new();
		assert!(without_one.due(Instant::now(), false));
	}

	#[test]
	fn a_running_turn_is_asked_about_no_more_right_after_an_ask() {
		let mut clock = Recents::new();
		let at = Instant::now();
		assert!(clock.due(at, true), "the first frame asks");
		assert!(!clock.due(at + Duration::from_millis(100), true));
		// A turn keeps the clock quiet even once the whole wait has gone by.
		assert!(!clock.due(at + AGAIN, true));
	}

	#[test]
	fn a_turn_that_ends_makes_the_next_frame_due_even_directly_after_an_ask() {
		let mut clock = Recents::new();
		let at = Instant::now();
		assert!(clock.due(at, true), "the first frame asks");
		assert!(clock.due(at, false), "the turn's end asks again");
		// The turn's end was the last ask, so the frame after it waits.
		assert!(!clock.due(at + Duration::from_millis(1), false));
	}

	#[test]
	fn an_idle_session_is_due_again_once_again_has_passed_and_not_before() {
		let mut clock = Recents::new();
		let at = Instant::now();
		assert!(clock.due(at, false), "the first frame asks");
		assert!(!clock.due(at + AGAIN - Duration::from_millis(1), false));
		assert!(clock.due(at + AGAIN, false));
		// The clock starts over from the ask it just made.
		assert!(!clock.due(at + AGAIN + Duration::from_millis(1), false));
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
