//! What `@` and `$ ` in the composer have to offer: the files of the workspace, read on a
//! thread so that typing never waits for the disk, and the last commands run.

use std::{
	path::PathBuf,
	sync::{
		Arc,
		mpsc::{Receiver, channel},
	},
	time::{Duration, Instant},
};

use refinery_tools::shell::recent_commands;
use refinery_tui::{Sources, mentions::PathIndex};

/// While a list is open, a walk of the workspace at least this old starts again.
const WALK_EVERY: Duration = Duration::from_secs(30);

#[derive(Default)]
pub(super) struct CompletionFeed {
	index: Option<Arc<PathIndex>>,
	walking: Option<Receiver<PathIndex>>,
	walked_at: Option<Instant>,
	/// The commands the composers were last given.
	commands: Vec<String>,
}

impl CompletionFeed {
	/// Whether a walk of the workspace has come back yet.
	pub fn walked(&self) -> bool {
		self.walked_at.is_some()
	}

	/// Start a walk of the workspace when none has come back and none is going, and again when
	/// the last one is old. Says whether one was started.
	pub fn walk_if_stale(&mut self, root: PathBuf) -> bool {
		let stale = self.walked_at.is_none_or(|at| at.elapsed() >= WALK_EVERY);
		if self.walking.is_some() || !stale {
			return false;
		}
		let (send, arrived) = channel();
		let started = std::thread::Builder::new()
			.name("workspace-index".to_string())
			.spawn(move || {
				let _ = send.send(PathIndex::walk(&root));
			})
			.is_ok();
		self.walking = started.then_some(arrived);
		started
	}

	/// What the composers do not have yet: a walk that has come back, or other last commands
	/// than before. `None` when they hold all of it.
	pub fn take_fresh(&mut self) -> Option<Arc<Sources>> {
		let mut fresh = false;
		if let Some(arrived) = &self.walking
			&& let Ok(index) = arrived.try_recv()
		{
			self.index = Some(Arc::new(index));
			self.walking = None;
			self.walked_at = Some(Instant::now());
			fresh = true;
		}
		let commands = recent_commands();
		if commands != self.commands {
			self.commands = commands;
			fresh = true;
		}
		fresh.then(|| {
			Arc::new(Sources {
				paths: self.index.clone().unwrap_or_default(),
				loaded: self.walked_at.is_some(),
				commands: self.commands.clone(),
			})
		})
	}
}
