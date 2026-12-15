//! A tab's conversation, kept in the memory file so that a later run can take it up again with
//! `/resume`.

use std::{
	sync::{Arc, Mutex},
	time::Duration,
};

use refinery_memory::{Store, Written};
use rig::message::{AssistantContent, Message, ToolResultContent, UserContent};

use crate::{mode::Mode, session::SessionState};

/// The conversations a workspace keeps. The oldest beyond this go when one more is saved.
const KEPT: usize = 100;

/// What stands in the file where a picture, a sound, a film or a document stood in the history.
const PICTURE: &str = "[a picture was here; it is not kept]";
const SOUND: &str = "[a sound was here; it is not kept]";
const FILM: &str = "[a film was here; it is not kept]";
const DOCUMENT: &str = "[a document was here; it is not kept]";
const DRAWN: &str = "[the model drew a picture here; it is not kept]";

/// One tab's conversation, and the write that keeps it in the file.
///
/// A turn's end asks for the tab's history to be written. The write runs as a task of its own,
/// one at a time for a tab, and when several are asked for before one can run, only the newest is
/// written. A clone shares the same write.
#[derive(Clone)]
pub(crate) struct Conversation(Arc<Shared>);

struct Shared {
	progress: Mutex<Progress>,
}

#[derive(Default)]
struct Progress {
	/// The file's row, once the first write has made it.
	id: Option<i64>,
	/// The last revision asked for. The file refuses a write older than what it holds.
	revision: i64,
	/// The newest history asked for and not yet written.
	pending: Option<Pending>,
	/// A write is running.
	writing: bool,
	/// Which conversation the tab is on. It changes when the tab starts over, so that a write
	/// still running for the one before does not hand back its row.
	generation: u64,
	/// Nothing more is written: the row was removed, or the file refused it.
	stopped: bool,
}

struct Pending {
	revision: i64,
	kept: Kept,
}

/// What the file holds of a tab: its whole history, with none of the media in it.
struct Kept {
	title: String,
	mode: String,
	turns: i64,
	tokens: i64,
	cost_usd: f64,
	/// The history as JSON.
	messages: String,
}

impl Shared {
	fn lock(&self) -> std::sync::MutexGuard<'_, Progress> {
		self.progress
			.lock()
			.unwrap_or_else(|error| error.into_inner())
	}

	/// The next history to write, with its revision and the conversation it belongs to. `None`
	/// when nothing is waiting, which ends the write.
	fn next(&self) -> Option<Pending> {
		let mut progress = self.lock();
		match progress.pending.take() {
			Some(pending) => Some(pending),
			None => {
				progress.writing = false;
				None
			}
		}
	}

	fn stop(&self) {
		let mut progress = self.lock();
		progress.pending = None;
		progress.stopped = true;
	}
}

impl Default for Conversation {
	fn default() -> Self {
		Self::new()
	}
}

impl Conversation {
	/// A conversation nothing has been written of yet.
	pub(crate) fn new() -> Self {
		Self(Arc::new(Shared {
			progress: Mutex::new(Progress::default()),
		}))
	}

	/// One the file already holds, at the revision it was read back with.
	pub(crate) fn resumed(id: i64, revision: i64) -> Self {
		let this = Self::new();
		{
			let mut progress = this.0.lock();
			progress.id = Some(id);
			progress.revision = revision;
		}
		this
	}

	/// The tab is on a new conversation, as after `/clear`. What was written before stays in the
	/// file as it was.
	pub(crate) fn start_over(&self) {
		let mut progress = self.0.lock();
		*progress = Progress {
			generation: progress.generation.wrapping_add(1),
			..Progress::default()
		};
	}

	/// The conversation `id` was removed from the file: nothing more is written to it.
	pub(crate) fn forgotten(&self, id: i64) {
		let mut progress = self.0.lock();
		if progress.id == Some(id) {
			progress.pending = None;
			progress.stopped = true;
		}
	}

	/// Write the tab's conversation as it is now. Nothing is written in a run that saves none,
	/// or whose memory file is not open.
	fn keep(&self, state: &SessionState) {
		if !refinery_memory::conversations_enabled() {
			return;
		}
		let Some(store) = refinery_memory::open_store() else {
			return;
		};
		let Some(kept) = kept(state) else {
			return;
		};
		let mut progress = self.0.lock();
		if progress.stopped {
			return;
		}
		progress.revision += 1;
		progress.pending = Some(Pending {
			revision: progress.revision,
			kept,
		});
		if progress.writing {
			return;
		}
		progress.writing = true;
		drop(progress);
		tokio::spawn(write(store, Arc::clone(&self.0)));
	}

	/// Whether a history is waiting to be written, or being written.
	fn busy(&self) -> bool {
		let progress = self.0.lock();
		progress.pending.is_some() || progress.writing
	}
}

/// Write the tab's conversation as it is now: when a turn ends, is cut off, or fails.
pub(crate) fn save(state: &SessionState) {
	state.conversation.keep(state);
}

/// Wait until every tab's conversation has reached the file, or `limit` has passed.
pub(crate) async fn flush(sessions: &[SessionState], limit: Duration) {
	let deadline = tokio::time::Instant::now() + limit;
	while sessions.iter().any(|state| state.conversation.busy()) {
		if tokio::time::Instant::now() >= deadline {
			return;
		}
		tokio::time::sleep(Duration::from_millis(10)).await;
	}
}

/// One tab's writes, one at a time, until nothing is waiting.
async fn write(store: Arc<Store>, shared: Arc<Shared>) {
	loop {
		let Some(Pending { revision, kept }) = shared.next() else {
			return;
		};
		let (id, generation) = {
			let progress = shared.lock();
			(progress.id, progress.generation)
		};
		let written = Written {
			revision,
			title: &kept.title,
			mode: &kept.mode,
			turns: kept.turns,
			tokens: kept.tokens,
			cost_usd: kept.cost_usd,
			messages: &kept.messages,
		};
		let made = id.is_none();
		let outcome = match id {
			Some(id) => store.keep_conversation(Some(id), written).await,
			None => store.keep_conversation(None, written).await,
		};
		match outcome {
			Ok(Some(id)) => {
				{
					let mut progress = shared.lock();
					if progress.generation == generation {
						progress.id = Some(id);
					}
				}
				if made && let Err(error) = store.trim_conversations(KEPT).await {
					shared.stop();
					refinery_memory::fail("the old conversations could not be removed", error);
				}
			}
			// There is no such row here any more: it was forgotten from the list.
			Ok(None) => shared.stop(),
			Err(error) => {
				shared.stop();
				refinery_memory::fail("the conversation could not be kept", error);
			}
		}
	}
}

/// What the file holds of a tab: its history as the model would see it in a later run, with a
/// line where each picture, sound, film or document stood. `None` for a tab that has said
/// nothing.
fn kept(state: &SessionState) -> Option<Kept> {
	if state.messages.is_empty() {
		return None;
	}
	let messages: Vec<Message> = state.messages.iter().cloned().map(without_media).collect();
	// A history is text and calls. There is nothing in it the encoder can refuse.
	let messages = serde_json::to_string(&messages).ok()?;
	// A key of this run that came back in what was said is not written to the file. The
	// redaction runs over the JSON, and so finds one wherever it is, in a call's arguments as
	// in an answer: the encoder leaves a key as it was said, and escapes only a quote, a
	// backslash and a control character.
	let messages = refinery_base::keys::redacted(&messages);
	Some(Kept {
		title: refinery_base::keys::redacted(&state.title),
		mode: state.mode.map(Mode::name).unwrap_or_default().to_string(),
		turns: turns(&state.messages),
		tokens: state.session_tokens.min(i64::MAX as u64) as i64,
		cost_usd: state.session_cost,
		messages,
	})
}

/// `message` with its media taken out and a line left where each stood.
pub(crate) fn without_media(message: Message) -> Message {
	match message {
		Message::User { mut content } => {
			for part in &mut content {
				if matches!(part, UserContent::Image(_)) {
					*part = UserContent::text(PICTURE);
				} else if matches!(part, UserContent::Audio(_)) {
					*part = UserContent::text(SOUND);
				} else if matches!(part, UserContent::Video(_)) {
					*part = UserContent::text(FILM);
				} else if matches!(part, UserContent::Document(_)) {
					*part = UserContent::text(DOCUMENT);
				} else if let UserContent::ToolResult(result) = part {
					for item in &mut result.content {
						if matches!(item, ToolResultContent::Image(_)) {
							*item = ToolResultContent::text(PICTURE);
						}
					}
				}
			}
			Message::User { content }
		}
		Message::Assistant(mut turn) => {
			for part in &mut turn.content {
				if matches!(part, AssistantContent::Image(_)) {
					*part = AssistantContent::text(DRAWN);
				}
			}
			Message::Assistant(turn)
		}
		system => system,
	}
}

/// The prompts the user sent: a user message with text of its own, and not one carrying a
/// tool's result.
pub(crate) fn turns(messages: &[Message]) -> i64 {
	messages
		.iter()
		.filter(|message| {
			matches!(
				message,
				Message::User { content }
					if content.iter().any(|part| matches!(part, UserContent::Text(_)))
			)
		})
		.count() as i64
}

/// The mode a conversation was saved in, for the tab that takes it up again. `None` for a name
/// this build does not know.
pub(crate) fn mode_of(name: &str) -> Option<Mode> {
	match name {
		"build" => Some(Mode::Build),
		"design" => Some(Mode::Design),
		_ => None,
	}
}

#[cfg(test)]
mod tests;
