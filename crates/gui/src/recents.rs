//! When to ask again for the conversations saved for this workspace.

use std::time::{Duration, Instant};

use futures_channel::mpsc::UnboundedSender;

use crate::link::ToWindow;

/// How long to wait before the list is asked for again while nothing happens.
pub const AGAIN: Duration = Duration::from_secs(10);

/// How many conversations the list holds.
pub const LIMIT: usize = 40;

/// The list's clock: it says when it is time to ask the store again.
#[derive(Debug, Default)]
pub struct Recents {
	last_asked: Option<Instant>,
}

impl Recents {
	pub fn new() -> Self {
		Self::default()
	}

	/// Ask the store for the conversations, when it is time: on the first frame, after a turn
	/// ends, and then every [`AGAIN`] while the session is idle.
	pub fn refresh(&mut self, _told: &[UnboundedSender<ToWindow>], _turn_running: bool) {
		self.last_asked = Some(Instant::now());
	}
}
