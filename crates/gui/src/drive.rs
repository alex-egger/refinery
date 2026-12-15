//! A session driven from a file, for a check with nobody at the window.
//!
//! `refinery-gui --drive <file>` opens the window as it always opens. Beside it, a thread reads
//! the file a step at a time and does what a person at the window would: types a line into the
//! composer and sends it, answers the call that is waiting, quits. It is told what the window
//! is told, so it knows when the session is idle and when a call waits; and everything it is
//! told is said on standard output, one line each beginning `gui: `, so a check can read what
//! happened without seeing the window.
//!
//! Most steps enter through the loop's own channel, behind the page, and exercise the loop, the
//! channels and the front-end. Three are taken at the window itself, and go in through the page's
//! own handlers ([`hands`](crate::hands)): `--type`, `--press Enter` and `--click`.

use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::task::Poll;
use std::thread;
use std::time::{Duration, Instant};

use futures_channel::mpsc::{UnboundedReceiver, UnboundedSender};
use futures_util::{StreamExt, task::noop_waker_ref};

use crate::items::Item;
use crate::link::{Answer, Hands, InputSender, SETTLE, ToWindow, answer, quit, submit};

/// How long a step waits for what it needs before the run gives up and ends the session.
pub const PATIENCE: Duration = Duration::from_secs(120);

/// How long the driver stays at the window once the turn it watched has landed, before it ends
/// the session. What is told in that moment is told to it too: the side hears of the saved
/// conversations then, a moment after a turn ends.
pub const LINGER: Duration = Duration::from_secs(1);

/// How long a step at the window gives the page to say it had what the step takes, and how long
/// it leaves before it asks again when the page has not: the page draws its composer, or a
/// call's answers, a moment after the loop commits them.
pub const DRAWN: Duration = Duration::from_millis(300);

/// How long the driver gives the loop to take what went in before it goes on as if nothing had.
/// The loop commits a prompt it takes in well under a second; Enter on an empty composer commits
/// nothing.
pub const TAKEN: Duration = Duration::from_secs(3);

/// One thing a driven run does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
	/// Type this into the composer and send it, once no turn is running.
	Say(String),
	/// Answer the call that is waiting.
	Answer(Answer),
	/// End the session the way `/q` does, once no turn is running.
	Quit,
	/// Let this long pass, told what happens meanwhile.
	Wait(Duration),
	/// Close the window, and wait for the session to end as it does when the window is closed.
	Close,
	/// Type this into the composer at the window, a key at a time, once no turn is running.
	Type(String),
	/// Press Enter in the composer at the window, once no turn is running.
	Enter,
	/// Click, at the window, the element the selector finds: once no turn is running, or once a
	/// call waits for its answer.
	Click(String),
}

/// How a driven run ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ran {
	/// Every step was taken.
	Finished,
	/// A step waited longer than it may for what it needed, and the session was asked to end.
	GaveUp,
}

/// The steps of a drive file. A line is sent as it is written, unless it is `--answer y`,
/// `--answer a` or `--answer n`, `--quit`, `--wait` and a number of seconds, `--close`,
/// `--type` and a text, `--press Enter`, or `--click` and a selector. Blank lines and lines
/// that begin with `#` are skipped.
pub fn parse(text: &str) -> Result<Vec<Step>, String> {
	let mut steps = Vec::new();
	for (number, line) in text.lines().enumerate() {
		let line = line.trim();
		match line {
			"" => {}
			_ if line.starts_with('#') => {}
			"--answer y" => steps.push(Step::Answer(Answer::Once)),
			"--answer a" => steps.push(Step::Answer(Answer::Always)),
			"--answer n" => steps.push(Step::Answer(Answer::Refuse)),
			"--quit" => steps.push(Step::Quit),
			"--close" => steps.push(Step::Close),
			"--press Enter" | "--press enter" => steps.push(Step::Enter),
			other if other.trim_start_matches("--").trim_start() == "wait" => {
				return Err(format!(
					"line {}: --wait needs a number of seconds",
					number + 1
				));
			}
			other if other.starts_with("--wait") => {
				let said = other.trim_start_matches("--wait").trim();
				let Ok(seconds) = said.parse::<f64>() else {
					return Err(format!(
						"line {}: --wait needs a number of seconds, not {said:?}",
						number + 1
					));
				};
				if !seconds.is_finite() || seconds < 0.0 {
					return Err(format!(
						"line {}: --wait needs a number of seconds, not {said:?}",
						number + 1
					));
				}
				steps.push(Step::Wait(Duration::from_secs_f64(seconds)));
			}
			other if other.starts_with("--type ") => {
				steps.push(Step::Type(other["--type ".len()..].trim().to_string()));
			}
			other if other.starts_with("--click ") => {
				steps.push(Step::Click(other["--click ".len()..].trim().to_string()));
			}
			other if other.starts_with("--") => {
				return Err(format!(
					"line {}: {other} is not a step a driven run knows",
					number + 1
				));
			}
			other => steps.push(Step::Say(other.to_string())),
		}
	}
	Ok(steps)
}

/// Take the steps, told as the window is told. Prints what happens. Blocks until the steps are
/// done or the loop's thread goes away.
pub fn run(
	steps: &[Step],
	told: UnboundedReceiver<ToWindow>,
	input: InputSender,
	window: UnboundedSender<ToWindow>,
	hands: UnboundedSender<Hands>,
	done: Receiver<bool>,
) -> Ran {
	Drive::new(told, input, window, PATIENCE, SETTLE, hands, done).take(steps)
}

/// What the run knows of the session, from what it has been told so far.
struct Drive {
	told: UnboundedReceiver<ToWindow>,
	input: InputSender,
	/// The page's own channel, for when the window is to be closed.
	window: UnboundedSender<ToWindow>,
	/// The page's channel for what is done at the window itself.
	hands: UnboundedSender<Hands>,
	/// How the page says whether it had what a step at the window takes.
	done: Receiver<bool>,
	/// How long a step may wait for what it needs.
	patience: Duration,
	/// How long an answer waits after the last key that went in.
	settle: Duration,
	/// Whether a turn is running, once the loop has said.
	busy: Option<bool>,
	/// When something that may be a prompt last went into the loop.
	sent: Option<Instant>,
	/// Whether the loop has committed anything since then. It draws a frame while it is idle, so
	/// its saying "idle" again is not word of what became of a prompt.
	pending: bool,
	/// The tool behind the call that waits, when one does.
	waiting: Option<String>,
	/// Whether a turn has run since the last prompt went in.
	turn_ran: bool,
}

impl Drive {
	fn new(
		told: UnboundedReceiver<ToWindow>,
		input: InputSender,
		window: UnboundedSender<ToWindow>,
		patience: Duration,
		settle: Duration,
		hands: UnboundedSender<Hands>,
		done: Receiver<bool>,
	) -> Self {
		Self {
			told,
			input,
			window,
			hands,
			done,
			patience,
			settle,
			busy: None,
			sent: None,
			pending: false,
			waiting: None,
			turn_ran: false,
		}
	}

	fn take(mut self, steps: &[Step]) -> Ran {
		for step in steps {
			// What each step waits for before it goes ahead, as a line says it.
			let wanted = match step {
				Step::Say(_) | Step::Quit | Step::Type(_) | Step::Enter => "an idle session",
				// A click is asked of the page again until the page has the element.
				Step::Click(_) => "the page to have the element",
				Step::Answer(_) => "a call to answer",
				Step::Wait(how_long) => {
					println!("gui: wait {how_long:?}");
					self.listen(*how_long);
					continue;
				}
				Step::Close => {
					// The window is closed from here; the session ends as it does when it is,
					// and what is told until the loop's thread is gone is said.
					println!("gui: close");
					let _ = self.window.unbounded_send(ToWindow::Close);
					self.listen(self.patience);
					return Ran::Finished;
				}
			};
			if let Some(why) = self.stuck(step) {
				println!("gui: gave up: {why}");
				quit(&self.input);
				return Ran::GaveUp;
			}
			if !self.wait_for(step) {
				println!("gui: gave up waiting for {wanted}");
				quit(&self.input);
				return Ran::GaveUp;
			}
			if matches!(step, Step::Say(_) | Step::Enter | Step::Click(_)) {
				self.turn_ran = false;
			}
			match step {
				Step::Say(text) => {
					println!("gui: send {text:?}");
					submit(&self.input, text);
				}
				Step::Answer(choice) => {
					// The call is answered only by a key that stands on its own, and the Enter
					// that sent the prompt was a key a moment ago.
					thread::sleep(self.settle);
					println!("gui: answer {choice:?}");
					answer(&self.input, *choice);
				}
				Step::Quit => {
					// A person at the window sees the turn land before they leave.
					self.listen(LINGER);
					println!("gui: quit");
					quit(&self.input);
				}
				Step::Type(text) => {
					println!("gui: type {text:?}");
					self.at_window(Hands::Type(text.clone()));
				}
				Step::Enter => {
					println!("gui: press Enter");
					self.at_window(Hands::Enter);
				}
				Step::Click(selector) => {
					println!("gui: click {selector:?}");
					self.at_window(Hands::Click(selector.clone()));
				}
				Step::Wait(_) | Step::Close => {}
			}
			if matches!(step, Step::Say(_) | Step::Enter | Step::Click(_)) {
				// What went in has not been heard of yet.
				self.sent = Some(Instant::now());
				self.pending = true;
			}
		}
		Ran::Finished
	}

	/// Do something at the window. Asked again each [`DRAWN`] until the page says it had what
	/// the step takes: the composer, or the element to click, which the page draws a moment after
	/// the loop commits them. Told meanwhile what the loop says. `false` when the page is gone or
	/// the patience runs out.
	fn at_window(&mut self, what: Hands) -> bool {
		let deadline = Instant::now() + self.patience;
		loop {
			// A click waits as long as an answer by key does for the last key that went in to
			// stand on its own: a click on a call's answer is a key to the workbench, which
			// takes one as an answer only then.
			if matches!(what, Hands::Click(_))
				&& let Some(sent) = self.sent
			{
				let left = self.settle.saturating_sub(sent.elapsed());
				if !left.is_zero() {
					thread::sleep(left);
				}
			}
			let _ = self.hands.unbounded_send(what.clone());
			let again = match self.done.recv_timeout(DRAWN) {
				Ok(true) => return true,
				Ok(false) => true,
				Err(RecvTimeoutError::Timeout) => true,
				Err(RecvTimeoutError::Disconnected) => false,
			};
			if !again || Instant::now() + DRAWN >= deadline {
				return false;
			}
			thread::sleep(DRAWN);
			// What the loop has said since is what brings the page what the step waits for.
			while let Poll::Ready(message) = self
				.told
				.poll_next_unpin(&mut std::task::Context::from_waker(noop_waker_ref()))
			{
				match message {
					Some(message) => self.hear(message),
					None => {
						println!("gui: the loop's thread is gone");
						return false;
					}
				}
			}
		}
	}

	/// Take what the window is told for this long, or until the loop's thread is gone.
	fn listen(&mut self, how_long: Duration) {
		let deadline = Instant::now() + how_long;
		while Instant::now() < deadline {
			match self
				.told
				.poll_next_unpin(&mut std::task::Context::from_waker(noop_waker_ref()))
			{
				Poll::Ready(Some(message)) => self.hear(message),
				Poll::Ready(None) => {
					println!("gui: the loop's thread is gone");
					return;
				}
				Poll::Pending => thread::sleep(Duration::from_millis(20)),
			}
		}
	}

	/// Why the step can never go ahead now, when it cannot: an answer is waited for, and the
	/// turn that would have asked for it has already ended.
	fn stuck(&self, step: &Step) -> Option<&'static str> {
		match step {
			Step::Answer(_)
				if self.waiting.is_none() && self.turn_ran && self.busy == Some(false) =>
			{
				Some("the turn ended and no call waited for an answer")
			}
			_ => None,
		}
	}

	/// Take what the window is told until the step can go ahead. `false` when the loop's thread
	/// goes away first, when the patience runs out, or when [`Self::stuck`] says it can never.
	fn wait_for(&mut self, step: &Step) -> bool {
		let deadline = Instant::now() + self.patience;
		loop {
			if self.ready_for(step) {
				return true;
			}
			if Instant::now() >= deadline {
				return false;
			}
			if let Some(why) = self.stuck(step) {
				println!("gui: gave up: {why}");
				return false;
			}
			// The receiver is a futures one and this is a plain thread: it is asked, and left
			// alone for a moment when nothing has come.
			let next = self
				.told
				.poll_next_unpin(&mut std::task::Context::from_waker(noop_waker_ref()));
			match next {
				Poll::Ready(Some(message)) => self.hear(message),
				Poll::Ready(None) => {
					println!("gui: the loop's thread is gone");
					return false;
				}
				Poll::Pending => thread::sleep(Duration::from_millis(20)),
			}
		}
	}

	fn ready_for(&self, step: &Step) -> bool {
		match step {
			// A prompt goes in once the loop has said the session is idle: before that the
			// splash is still up, and a turn in flight would only queue it. And once nothing is
			// in it that has not been heard of.
			Step::Say(_) | Step::Quit | Step::Type(_) | Step::Enter => self.idle(),
			// A click is asked of the page again until the page has the element.
			Step::Click(_) => true,
			Step::Answer(_) => self.waiting.is_some(),
			Step::Wait(_) | Step::Close => true,
		}
	}

	/// Whether the session is idle, and nothing is in the loop that it has not committed since.
	fn idle(&self) -> bool {
		self.busy == Some(false)
			&& (!self.pending || self.sent.is_some_and(|at| at.elapsed() >= TAKEN))
	}

	/// Note what was told, and say it.
	fn hear(&mut self, message: ToWindow) {
		if matches!(message, ToWindow::Item { .. } | ToWindow::Approval(_)) {
			self.pending = false;
		}
		match message {
			ToWindow::Item { item, .. } => println!("gui: {}", said_of(&item)),
			ToWindow::Status(facts) => {
				let busy = facts.busy();
				if self.busy != Some(busy) {
					println!("gui: {}", if busy { "turn started" } else { "idle" });
					self.busy = Some(busy);
					self.turn_ran |= busy;
				}
			}
			ToWindow::Approval(card) => {
				match card.as_ref() {
					Some(card) => println!(
						"gui: approval {} {}",
						card.tool,
						card.command
							.as_deref()
							.map(|command| format!("wants to run: {command}"))
							.or_else(|| card.about.first().cloned())
							.unwrap_or_default()
					),
					None => println!("gui: approval gone"),
				}
				self.waiting = card.map(|card| card.tool);
			}
			ToWindow::Secret(asked) => {
				if asked.is_some() {
					println!("gui: asked for a secret");
				}
			}
			ToWindow::FirstRun(_) => println!("gui: the machine has no model to answer with"),
			ToWindow::Boot(splash) => {
				if splash.complete {
					println!("gui: boot complete");
				}
			}
			ToWindow::Tick | ToWindow::Close => {}
			ToWindow::Recents(saved) => println!("gui: {} conversations saved", saved.len()),
		}
	}
}

/// What a committed block is, in one line.
fn said_of(item: &Item) -> String {
	match item {
		Item::User { text } => format!("item user {text:?}"),
		Item::Assistant { markdown } => {
			format!("item assistant {} chars", markdown.chars().count())
		}
		Item::ToolCall { name, arguments } => format!("item tool_call {name} {arguments}"),
		Item::ToolResult {
			name,
			is_error,
			body,
			..
		} => {
			let how = if *is_error { "error" } else { "ok" };
			format!("item tool_result {name} {how} {} lines", body.len())
		}
		Item::Note { title, body } => format!(
			"item note {title} · {}",
			body.first().map(String::as_str).unwrap_or("")
		),
		Item::NoteLine { title, rest } => format!("item note_line {title} {rest}"),
		Item::Error { message } => format!("item error {message}"),
		Item::Reasoning { text } => format!("item reasoning {} chars", text.chars().count()),
		Item::Footer(_) => "item footer".to_string(),
		Item::Banner(banner) => {
			format!("item banner {} through {}", banner.model, banner.provider)
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::{
		items::TurnFacts,
		link::ApprovalCard,
		status::{Status, Turn},
	};
	use refinery_tui::TurnUiState;

	use futures_channel::mpsc::{UnboundedReceiver, UnboundedSender};
	use std::sync::Arc;
	use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

	/// A channel with nobody at the sending end, for what a test never sends.
	fn silent() -> UnboundedSender<ToWindow> {
		futures_channel::mpsc::unbounded::<ToWindow>().0
	}

	/// The page's end of the channel for what is done at the window, dropped at once: no
	/// page is behind these runs.
	fn hands() -> UnboundedSender<Hands> {
		futures_channel::mpsc::unbounded::<Hands>().0
	}

	/// The page's end of the way it says whether it had what a step takes, the same.
	fn done() -> Receiver<bool> {
		std::sync::mpsc::channel::<bool>().1
	}

	/// The page's end of a run, as a thread: notes what it is told and when, counts it where
	/// the test can read the count, and says of each thing whether the page had what it takes.
	fn page_end(
		mut told: UnboundedReceiver<Hands>,
		done: std::sync::mpsc::Sender<bool>,
		count: Arc<AtomicUsize>,
		has: impl Fn(&Hands) -> bool + Send + 'static,
	) -> thread::JoinHandle<Vec<(Instant, Hands)>> {
		thread::spawn(move || {
			let mut heard = Vec::new();
			loop {
				match told
					.poll_next_unpin(&mut std::task::Context::from_waker(noop_waker_ref()))
				{
					Poll::Ready(Some(what)) => {
						count.fetch_add(1, Ordering::SeqCst);
						let _ = done.send(has(&what));
						heard.push((Instant::now(), what));
					}
					Poll::Ready(None) => return heard,
					Poll::Pending => thread::sleep(Duration::from_millis(5)),
				}
			}
		})
	}

	/// The call that waits, as the loop tells of it.
	fn waiting() -> ToWindow {
		ToWindow::Approval(Some(ApprovalCard {
			request_id: 9,
			session_id: 0,
			tool: "shell".into(),
			command: Some("echo hi".into()),
			about: Vec::new(),
			remembers: false,
		}))
	}

	fn session() -> (UnboundedSender<ToWindow>, UnboundedReceiver<ToWindow>) {
		futures_channel::mpsc::unbounded::<ToWindow>()
	}

	#[test]
	fn a_file_is_read_into_steps_and_its_comments_are_skipped() {
		let steps = parse("# the smoke\n\nrun echo hi\n  --answer y\n--quit\n");
		assert_eq!(
			steps.expect("every line is a step"),
			vec![
				Step::Say("run echo hi".into()),
				Step::Answer(Answer::Once),
				Step::Quit,
			]
		);
	}

	/// Closing the window is asked of the page, on its own channel, and the run then listens
	/// until the loop's thread is gone.
	#[test]
	fn closing_the_window_asks_the_page_and_waits_for_the_loop() {
		assert_eq!(parse("--close"), Ok(vec![Step::Close]));
		let (told_by, told) = session();
		let (window_by, mut window) = futures_channel::mpsc::unbounded::<ToWindow>();
		let (input, _read) = tokio::sync::mpsc::unbounded_channel();
		let run = thread::spawn(move || {
			Drive::new(
				told,
				input,
				window_by,
				Duration::from_secs(5),
				Duration::ZERO,
				hands(),
				done(),
			)
			.take(&[Step::Close])
		});
		// The run sends from its own thread: the ask is waited for, not read at once.
		let asked = (0..400).find_map(|_| match window.try_recv() {
			Ok(message) => Some(message),
			Err(_) => {
				thread::sleep(Duration::from_millis(5));
				None
			}
		});
		assert_eq!(asked, Some(ToWindow::Close), "the page is asked to close");
		drop(told_by);
		assert_eq!(run.join().expect("the run's thread"), Ran::Finished);
	}

	#[test]
	fn a_wait_is_a_number_of_seconds() {
		assert_eq!(
			parse("--wait 2.5"),
			Ok(vec![Step::Wait(Duration::from_millis(2500))])
		);
		assert_eq!(
			parse("--wait 3\n--wait"),
			Err("line 2: --wait needs a number of seconds".into())
		);
		assert_eq!(
			parse("--wait soon"),
			Err("line 1: --wait needs a number of seconds, not \"soon\"".into())
		);
	}

	#[test]
	fn a_switch_the_run_does_not_know_names_its_line() {
		assert_eq!(
			parse("hello\n--fly"),
			Err("line 2: --fly is not a step a driven run knows".into())
		);
	}

	#[test]
	fn an_empty_file_is_no_steps() {
		assert_eq!(parse("\n# only a comment\n"), Ok(Vec::new()));
	}

	fn idle() -> ToWindow {
		ToWindow::Status(Box::new(Status {
			model: "m".into(),
			..Default::default()
		}))
	}

	fn busy() -> ToWindow {
		ToWindow::Status(Box::new(Status {
			model: "m".into(),
			turn: Some(Turn::of(&TurnUiState::new())),
			..Default::default()
		}))
	}

	/// A driven run waits for the loop to say the session is idle before it sends anything, and
	/// then sends the text as the window does.
	#[test]
	fn nothing_is_sent_while_a_turn_is_running() {
		let (told_by, told) = session();
		let (input, mut read) = tokio::sync::mpsc::unbounded_channel();
		let run = thread::spawn(move || {
			Drive::new(
				told,
				input,
				silent(),
				Duration::from_secs(5),
				Duration::ZERO,
				hands(),
				done(),
			)
			.take(&[Step::Say("hello".into())])
		});
		let _ = told_by.unbounded_send(busy());
		let _ = told_by.unbounded_send(busy());
		assert!(
			read.try_recv().is_err(),
			"a turn is running: nothing goes in"
		);
		let _ = told_by.unbounded_send(idle());
		assert_eq!(run.join().expect("the run's thread"), Ran::Finished);
		let pasted = read.try_recv().expect("the text was pasted");
		let enter = read.try_recv().expect("and sent");
		assert!(matches!(&pasted, crossterm::event::Event::Paste(text) if text == "hello"));
		assert!(
			matches!(&enter, crossterm::event::Event::Key(key) if key.code == crossterm::event::KeyCode::Enter)
		);
	}

	#[test]
	fn an_answer_waits_for_the_call_and_then_goes_in_as_its_key() {
		let (told_by, told) = session();
		let (input, mut read) = tokio::sync::mpsc::unbounded_channel();
		let run = thread::spawn(move || {
			Drive::new(
				told,
				input,
				silent(),
				Duration::from_secs(5),
				Duration::ZERO,
				hands(),
				done(),
			)
			.take(&[Step::Answer(Answer::Always)])
		});
		let _ = told_by.unbounded_send(idle());
		assert!(read.try_recv().is_err(), "no call waits: no answer");
		let _ = told_by.unbounded_send(ToWindow::Approval(Some(ApprovalCard {
			request_id: 7,
			session_id: 0,
			tool: "grep".into(),
			command: None,
			about: vec!["wants to: look".into()],
			remembers: true,
		})));
		assert_eq!(run.join().expect("the run's thread"), Ran::Finished);
		assert!(matches!(
			read.try_recv().expect("the answer"),
			crossterm::event::Event::Key(key) if key.code == crossterm::event::KeyCode::Char('a')
		));
	}

	/// The steps at the window are read from the file, and go to the page in their order.
	#[test]
	fn the_steps_at_the_window_are_read_and_go_to_the_page() {
		assert_eq!(
			parse("--type hello there\n--press Enter\n--click button.send"),
			Ok(vec![
				Step::Type("hello there".into()),
				Step::Enter,
				Step::Click("button.send".into()),
			])
		);
		let (told_by, told) = session();
		let (page_by, page) = futures_channel::mpsc::unbounded::<Hands>();
		let (done, done_with) = std::sync::mpsc::channel();
		let count = Arc::new(AtomicUsize::new(0));
		let page = page_end(page, done, Arc::clone(&count), |_| true);
		let (input, _read) = tokio::sync::mpsc::unbounded_channel();
		let run = thread::spawn(move || {
			Drive::new(
				told,
				input,
				silent(),
				Duration::from_secs(5),
				Duration::ZERO,
				page_by,
				done_with,
			)
			.take(&[
				Step::Type("hello there".into()),
				Step::Enter,
				Step::Click("button.send".into()),
			])
		});
		thread::sleep(Duration::from_millis(50));
		assert_eq!(
			count.load(Ordering::SeqCst),
			0,
			"the loop has not said the session is idle: nothing is done"
		);
		let _ = told_by.unbounded_send(idle());
		assert_eq!(run.join().expect("the run's thread"), Ran::Finished);
		let heard: Vec<Hands> = page
			.join()
			.expect("the page's thread")
			.into_iter()
			.map(|(_, what)| what)
			.collect();
		assert_eq!(
			heard,
			vec![
				Hands::Type("hello there".into()),
				Hands::Enter,
				Hands::Click("button.send".into()),
			]
		);
	}

	/// A step at the window is asked again until the page has what it takes, and what the loop
	/// says meanwhile is heard.
	#[test]
	fn a_step_at_the_window_is_asked_again_until_the_page_has_it() {
		let (told_by, told) = session();
		let (page_by, page) = futures_channel::mpsc::unbounded::<Hands>();
		let (done, done_with) = std::sync::mpsc::channel();
		let asked = Arc::new(AtomicUsize::new(0));
		let times = Arc::clone(&asked);
		let page = page_end(page, done, Arc::new(AtomicUsize::new(0)), move |what| {
			matches!(what, Hands::Click(_)) && times.fetch_add(1, Ordering::SeqCst) >= 2
		});
		let (input, _read) = tokio::sync::mpsc::unbounded_channel();
		let run = thread::spawn(move || {
			Drive::new(
				told,
				input,
				silent(),
				Duration::from_secs(5),
				Duration::ZERO,
				page_by,
				done_with,
			)
			.take(&[Step::Click("button.answer.yes".into())])
		});
		let _ = told_by.unbounded_send(waiting());
		assert_eq!(run.join().expect("the run's thread"), Ran::Finished);
		assert_eq!(
			page.join().expect("the page's thread").len(),
			3,
			"asked twice without the button, and once with it"
		);
	}

	/// After Enter nothing more goes in until the loop has committed something: it draws a frame
	/// while it is idle, and its saying so again is no word on the prompt.
	#[test]
	fn after_enter_nothing_goes_in_until_the_loop_commits_something() {
		let (told_by, told) = session();
		let (page_by, page) = futures_channel::mpsc::unbounded::<Hands>();
		let (done, done_with) = std::sync::mpsc::channel();
		let count = Arc::new(AtomicUsize::new(0));
		let page = page_end(page, done, Arc::clone(&count), |_| true);
		let (input, _read) = tokio::sync::mpsc::unbounded_channel();
		let run = thread::spawn(move || {
			Drive::new(
				told,
				input,
				silent(),
				Duration::from_secs(5),
				Duration::ZERO,
				page_by,
				done_with,
			)
			.take(&[Step::Enter, Step::Type("more".into())])
		});
		let _ = told_by.unbounded_send(idle());
		// The idle frames the loop draws with the prompt in it are no word on the prompt.
		let _ = told_by.unbounded_send(idle());
		let _ = told_by.unbounded_send(idle());
		thread::sleep(Duration::from_millis(150));
		assert_eq!(
			count.load(Ordering::SeqCst),
			1,
			"the loop has not committed the prompt: nothing more is typed"
		);
		let _ = told_by.unbounded_send(ToWindow::Item {
			session: 0,
			item: Item::User {
				text: "a prompt".into(),
			},
		});
		assert_eq!(run.join().expect("the run's thread"), Ran::Finished);
		let heard: Vec<Hands> = page
			.join()
			.expect("the page's thread")
			.into_iter()
			.map(|(_, what)| what)
			.collect();
		assert_eq!(heard, vec![Hands::Enter, Hands::Type("more".into())]);
	}

	/// A click that answers a call waits as long as an answer by key does, counted from the key
	/// that sent the prompt.
	#[test]
	fn a_click_that_answers_a_call_waits_for_the_prompt_s_key_to_stand_alone() {
		let (told_by, told) = session();
		let (page_by, page) = futures_channel::mpsc::unbounded::<Hands>();
		let (done, done_with) = std::sync::mpsc::channel();
		let shown = Arc::new(AtomicBool::new(false));
		let has_it = Arc::clone(&shown);
		let page = page_end(page, done, Arc::new(AtomicUsize::new(0)), move |what| {
			!matches!(what, Hands::Click(_)) || has_it.load(Ordering::SeqCst)
		});
		let (input, _read) = tokio::sync::mpsc::unbounded_channel();
		let run = thread::spawn(move || {
			Drive::new(
				told,
				input,
				silent(),
				Duration::from_secs(5),
				Duration::from_millis(900),
				page_by,
				done_with,
			)
			.take(&[Step::Enter, Step::Click("button.answer.yes".into())])
		});
		let _ = told_by.unbounded_send(idle());
		let _ = told_by.unbounded_send(waiting());
		shown.store(true, Ordering::SeqCst);
		assert_eq!(run.join().expect("the run's thread"), Ran::Finished);
		let heard = page.join().expect("the page's thread");
		let pressed = heard[0].0;
		let clicked = heard
			.iter()
			.find(|(_, what)| matches!(what, Hands::Click(_)))
			.expect("the click");
		assert!(
			clicked.0 - pressed >= Duration::from_millis(900),
			"the click came {:?} after Enter",
			clicked.0 - pressed
		);
	}

	#[test]
	fn a_loop_that_goes_away_ends_the_run() {
		let (told_by, told) = session();
		drop(told_by);
		let (input, _read) = tokio::sync::mpsc::unbounded_channel();
		assert_eq!(
			Drive::new(
				told,
				input,
				silent(),
				Duration::from_secs(5),
				Duration::ZERO,
				hands(),
				done(),
			)
			.take(&[Step::Say("hello".into())]),
			Ran::GaveUp
		);
	}

	/// Silence from the loop is `Pending` on the receiver, which is what a plain thread sees
	/// between messages: it is waited through, and not read as the loop being gone.
	#[test]
	fn silence_is_waited_through_until_the_patience_runs_out() {
		let (told_by, told) = session();
		let (input, _read) = tokio::sync::mpsc::unbounded_channel();
		let started = Instant::now();
		assert_eq!(
			Drive::new(
				told,
				input,
				silent(),
				Duration::from_millis(60),
				Duration::ZERO,
				hands(),
				done(),
			)
			.take(&[Step::Quit]),
			Ran::GaveUp
		);
		assert!(started.elapsed() >= Duration::from_millis(60));
		drop(told_by);
	}

	#[test]
	fn what_is_told_is_said_in_one_line_each() {
		assert_eq!(
			said_of(&Item::User { text: "hi".into() }),
			"item user \"hi\""
		);
		assert_eq!(
			said_of(&Item::Assistant {
				markdown: "abc".into()
			}),
			"item assistant 3 chars"
		);
		assert_eq!(
			said_of(&Item::ToolResult {
				name: "shell".into(),
				is_error: true,
				elapsed: None,
				body: vec!["x".into(), "y".into()],
			}),
			"item tool_result shell error 2 lines"
		);
		assert_eq!(said_of(&Item::Footer(TurnFacts::default())), "item footer");
	}
}
