//! A session driven from a file, for a check with nobody at the window.
//!
//! `refinery-gui --drive <file>` opens the window as it always opens. Beside it, a thread reads
//! the file a step at a time and does what a person at the window would: types a line into the
//! composer and sends it, answers the call that is waiting, quits. It is told what the window
//! is told, so it knows when the session is idle and when a call waits; and everything it is
//! told is said on standard output, one line each beginning `gui: `, so a check can read what
//! happened without seeing the window. The keys still enter through the window's own door: a
//! driven run exercises the loop, the channels and the front-end, and not the renderer.

use std::task::Poll;
use std::thread;
use std::time::{Duration, Instant};

use futures_channel::mpsc::{UnboundedReceiver, UnboundedSender};
use futures_util::{StreamExt, task::noop_waker_ref};

use crate::items::Item;
use crate::link::{Answer, InputSender, SETTLE, ToWindow, answer, quit, submit};

/// How long a step waits for what it needs before the run gives up and ends the session.
pub const PATIENCE: Duration = Duration::from_secs(120);

/// How long the driver stays at the window once the turn it watched has landed, before it ends
/// the session. What is told in that moment is told to it too: the side hears of the saved
/// conversations then, a moment after a turn ends.
pub const LINGER: Duration = Duration::from_secs(1);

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
/// `--answer a` or `--answer n`, `--quit`, `--wait` and a number of seconds, or `--close`.
/// Blank lines and lines that begin with `#` are skipped.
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
) -> Ran {
	Drive::new(told, input, window, PATIENCE, SETTLE).take(steps)
}

/// What the run knows of the session, from what it has been told so far.
struct Drive {
	told: UnboundedReceiver<ToWindow>,
	input: InputSender,
	/// The page's own channel, for when the window is to be closed.
	window: UnboundedSender<ToWindow>,
	/// How long a step may wait for what it needs.
	patience: Duration,
	/// How long an answer waits after the call it answers was heard of.
	settle: Duration,
	/// Whether a turn is running, once the loop has said.
	busy: Option<bool>,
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
	) -> Self {
		Self {
			told,
			input,
			window,
			patience,
			settle,
			busy: None,
			waiting: None,
			turn_ran: false,
		}
	}

	fn take(mut self, steps: &[Step]) -> Ran {
		for step in steps {
			// What each step waits for before it goes ahead, as a line says it.
			let wanted = match step {
				Step::Say(_) | Step::Quit => "an idle session",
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
			if matches!(step, Step::Say(_)) {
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
				Step::Wait(_) | Step::Close => {}
			}
		}
		Ran::Finished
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
			// splash is still up, and a turn in flight would only queue it.
			Step::Say(_) | Step::Quit => self.busy == Some(false),
			Step::Answer(_) => self.waiting.is_some(),
			Step::Wait(_) | Step::Close => true,
		}
	}

	/// Note what was told, and say it.
	fn hear(&mut self, message: ToWindow) {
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

	/// A channel with nobody at the sending end, for what a test never sends.
	fn silent() -> UnboundedSender<ToWindow> {
		futures_channel::mpsc::unbounded::<ToWindow>().0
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
				Duration::ZERO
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
				Duration::ZERO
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
