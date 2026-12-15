//! The two channels between the agent loop's thread and the window's, and the window's ends of
//! them, handed from `main` to the page.
//!
//! The loop's thread tells the window through [`ToWindow`], on a channel the page polls. The
//! window answers through the loop's own input: what the terminal's keys would have produced, on
//! the receiver the loop was given when it asked the front-end for its event reader. So text
//! goes in as a paste followed by Enter, a call waiting for the user is answered by the key the
//! terminal takes, and quitting is the `/q` the terminal takes. Nothing of the loop is written
//! a second time.

use std::cell::RefCell;
use std::time::Duration;

use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};
use futures_channel::mpsc::UnboundedReceiver;
use refinery_tui::SessionId;
use tokio::sync::mpsc;

use crate::{items::Item, status::Status};

/// The loop's input, as the loop reads it.
pub type InputSender = mpsc::UnboundedSender<Event>;

/// What the loop's thread tells the window.
#[derive(Debug, Clone, PartialEq)]
pub enum ToWindow {
	/// A block was committed to a session's transcript.
	Item { session: SessionId, item: Item },
	/// The facts of the deck and the status line, as of the loop's last frame.
	Status(Box<Status>),
	/// The boot splash: what it says, and whether the session is ready.
	Boot(Boot),
	/// A call is waiting for the user, or the one that waited is answered or gone.
	Approval(Option<ApprovalCard>),
	/// A secret is being asked for, or the ask is over.
	Secret(Option<Vec<String>>),
	/// The machine has no model to answer with: what the first-run screen says.
	FirstRun(Vec<String>),
	/// Nothing new: a nudge to look at the clocks again, for what has been running how long.
	Tick,
	/// The window is to close, as it is when its close button is pressed. Only a driven run
	/// sends this: it is how a check leaves a session from the window's own door.
	Close,
	/// The conversations saved for this workspace, newest first. Asked for by the front-end
	/// when it is time to ask again; the list is what `/resume` lists.
	Recents(Vec<Saved>),
}

/// The boot splash, as the terminal draws it. Before the loop has drawn one it says nothing.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Boot {
	pub lines: Vec<String>,
	/// How long until the session is ready, once that is known.
	pub ready_in: Option<Duration>,
	pub complete: bool,
}

/// A conversation saved for this workspace, as `/resume` lists it.
#[derive(Debug, Clone, PartialEq)]
pub struct Saved {
	pub id: i64,
	pub title: String,
	/// `build`, `design`, or empty.
	pub mode: String,
	pub turns: i64,
	pub tokens: i64,
	pub cost_usd: f64,
	/// When it was last written, as the store keeps it.
	pub updated_at: String,
}

/// A call that waits for the user.
#[derive(Debug, Clone, PartialEq)]
pub struct ApprovalCard {
	pub request_id: u64,
	pub session_id: SessionId,
	/// The tool behind the call.
	pub tool: String,
	/// The command a shell call wants to run, as it was given.
	pub command: Option<String>,
	/// What else is to be said of it: where it runs and for how long; or what a tool says it
	/// will do.
	pub about: Vec<String>,
	/// Whether "always" is an answer. A tool can go unasked for the rest of the run; a shell
	/// command is arbitrary, and asks every time.
	pub remembers: bool,
}

/// An answer to a waiting call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
	Once,
	Always,
	Refuse,
}

/// What quits the session, typed as the terminal takes it.
pub const QUIT: &str = "/q";

/// How long to let pass after the last key went in before a waiting call is answered. The
/// workbench takes a key as an answer only when it stands on its own, and for a moment after
/// the Enter that sent a prompt every key is the next letter of a sentence to it.
pub const SETTLE: Duration = Duration::from_millis(600);

/// The window's ends of both channels: what the loop tells it, and how it answers.
pub struct WindowEnds {
	pub told: UnboundedReceiver<ToWindow>,
	pub input: InputSender,
}

thread_local! {
	static WINDOW_ENDS: RefCell<Option<WindowEnds>> = const { RefCell::new(None) };
}

/// `main` leaves the window's ends here for the page. Both run on the main thread.
pub fn hand_over(ends: WindowEnds) {
	WINDOW_ENDS.with(|slot| *slot.borrow_mut() = Some(ends));
}

/// The page takes the window's ends, once.
pub fn take_over() -> Option<WindowEnds> {
	WINDOW_ENDS.with(|slot| slot.borrow_mut().take())
}

/// What a hand does at the window, as a check with nobody there does it: the page is handed
/// the events a key or a click brings, and they go in through its own handlers.
#[derive(Debug, Clone, PartialEq)]
pub enum Hands {
	/// Type this into the composer, a key at a time.
	Type(String),
	/// Press Enter in the composer.
	Enter,
	/// Click the element a selector finds.
	Click(String),
}

/// The page's end of a driven run's acting at the window: what it is told to do there, and the
/// way it says whether it had what that takes, the composer or the element to click.
#[derive(Debug)]
pub struct Acting {
	pub told: UnboundedReceiver<Hands>,
	pub done: std::sync::mpsc::Sender<bool>,
}

thread_local! {
	static ACTING: RefCell<Option<Acting>> = const { RefCell::new(None) };
}

/// `main` leaves here the page's end of it, for a driven run.
pub fn hand_acting(acting: Acting) {
	ACTING.with(|slot| *slot.borrow_mut() = Some(acting));
}

/// The page takes it, once.
pub fn take_acting() -> Option<Acting> {
	ACTING.with(|slot| slot.borrow_mut().take())
}

/// The events that put text in the composer and submit it: the paste, then Enter.
pub fn submission(text: &str) -> Vec<Event> {
	vec![
		Event::Paste(text.to_string()),
		Event::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
	]
}

/// The event that answers a waiting call: the key the terminal takes for that answer.
pub fn answer_key(answer: Answer) -> Event {
	let key = match answer {
		Answer::Once => KeyCode::Char('y'),
		Answer::Always => KeyCode::Char('a'),
		Answer::Refuse => KeyCode::Char('n'),
	};
	Event::Key(KeyEvent::new(key, KeyModifiers::NONE))
}

/// The event that leaves a prompt without answering it.
pub fn cancel_key() -> Event {
	Event::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE))
}

/// Send text as a prompt, or as a slash command when it starts with one. `false` once the loop
/// is gone and nothing is left to read it.
pub fn submit(input: &InputSender, text: &str) -> bool {
	submission(text)
		.into_iter()
		.all(|event| input.send(event).is_ok())
}

/// Answer a waiting call.
pub fn answer(input: &InputSender, answer: Answer) -> bool {
	input.send(answer_key(answer)).is_ok()
}

/// Leave a prompt unanswered.
pub fn cancel(input: &InputSender) -> bool {
	input.send(cancel_key()).is_ok()
}

/// End the session the way the terminal's `/q` does.
pub fn quit(input: &InputSender) -> bool {
	submit(input, QUIT)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn text_goes_in_as_a_paste_and_is_sent_by_the_enter_after_it() {
		let events = submission("find the bug");
		assert_eq!(
			events,
			vec![
				Event::Paste("find the bug".to_string()),
				Event::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
			]
		);
	}

	#[test]
	fn each_answer_is_the_key_the_terminal_takes() {
		let key = |answer| match answer_key(answer) {
			Event::Key(key) => key.code,
			_ => KeyCode::Null,
		};
		assert_eq!(key(Answer::Once), KeyCode::Char('y'));
		assert_eq!(key(Answer::Always), KeyCode::Char('a'));
		assert_eq!(key(Answer::Refuse), KeyCode::Char('n'));
	}

	#[tokio::test]
	async fn the_loop_reads_what_the_window_sends_in_the_order_it_was_sent() {
		let (input, mut read) = tokio::sync::mpsc::unbounded_channel::<Event>();
		assert!(submit(&input, "/status"));
		assert!(answer(&input, Answer::Always));
		assert!(cancel(&input));
		assert!(quit(&input));
		let mut got = Vec::new();
		while let Ok(event) = read.try_recv() {
			got.push(event);
		}
		assert_eq!(
			got.len(),
			6,
			"two for the command, one for each key, two for the quit"
		);
		assert!(matches!(got[0], Event::Paste(ref text) if text == "/status"));
		assert!(matches!(got[1], Event::Key(ref key) if key.code == KeyCode::Enter));
		assert!(matches!(got[2], Event::Key(ref key) if key.code == KeyCode::Char('a')));
		assert!(matches!(got[3], Event::Key(ref key) if key.code == KeyCode::Esc));
		assert!(matches!(got[4], Event::Paste(ref text) if text == "/q"));
	}

	#[test]
	fn a_channel_nobody_reads_refuses_the_send() {
		let (input, read) = tokio::sync::mpsc::unbounded_channel::<Event>();
		drop(read);
		assert!(!submit(&input, "anyone"));
		assert!(!answer(&input, Answer::Once));
	}

	#[test]
	fn the_page_takes_the_ends_once() {
		let (_told_by, told) = futures_channel::mpsc::unbounded::<ToWindow>();
		let (input, _read) = tokio::sync::mpsc::unbounded_channel::<Event>();
		hand_over(WindowEnds { told, input });
		assert!(take_over().is_some(), "the page finds them");
		assert!(take_over().is_none(), "and nobody finds them twice");
	}
}
