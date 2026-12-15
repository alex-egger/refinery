//! `GuiFrontEnd`: the window's answer to what the loop asks of a screen.
//!
//! It is the second implementation of [`FrontEnd`]. The tab state is the terminal's own
//! [`Workbench`], so keys route and calls queue exactly as they do in the terminal. What the
//! terminal would have drawn is not drawn here: it is sent to the window as plain data, on a
//! channel the page polls, and laid out there.

use std::sync::{
	Arc, Mutex,
	atomic::{AtomicBool, Ordering},
};

use crossterm::event::Event;
use futures_channel::mpsc::UnboundedSender;
use ratatui::text::{Line, Span};
use refinery_tools::approval::{ApprovalRequest, ApprovalSubject};
use refinery_tui::{
	BannerFacts, BootState, Composer, FirstRun, FrontEnd, Message, SecretPrompt, SessionId,
	StatusSnapshot, TurnFooter, Verbosity, Workbench,
};
use serde_json::Value;
use tokio::sync::mpsc;

use refinery_base::Result;

use crate::{
	items::{Banner, Item, TurnFacts, text_of_lines},
	link::{ApprovalCard, Boot, ToWindow, cancel_key},
	recents::Recents,
	status::Status,
};

/// How wide and tall the window pretends a screen is when it asks the terminal's own screens
/// for their lines. The lines are only read for what they say.
const ASKED_WIDTH: u16 = 80;
const SPLASH_HEIGHT: u16 = 14;
const ASK_HEIGHT: u16 = 24;

pub struct GuiFrontEnd {
	/// Who is told what the loop does: the page, and a driven run when there is one.
	told: Vec<UnboundedSender<ToWindow>>,
	/// The loop's input, handed over when the loop asks for its event reader.
	input: Mutex<Option<mpsc::UnboundedReceiver<Event>>>,
	/// The other end of the same channel: what the front-end itself sends into the loop.
	own: mpsc::UnboundedSender<Event>,
	workbench: Workbench,
	/// The context gauge, as the terminal keeps it: the estimate walks the whole history, so it
	/// is taken only when the history has grown.
	context_tokens: usize,
	context_seen: Option<usize>,
	context_limit: Option<usize>,
	/// The splash's frame, moved on by each tick the loop gives.
	tick: usize,
	/// The call the window was last told about, so it is told only when that changes.
	approval_shown: Option<u64>,
	/// Whether the window is being asked for a secret.
	secret_shown: bool,
	/// Raised when the loop reached the first-run screen, which this window cannot answer: the
	/// loop then ends on its own, and the window stays up to say why.
	setup_needed: Arc<AtomicBool>,
	/// Whether a call waits for the user, for whoever ends the session once the window is
	/// closed: a waiting call takes every key but its answers, so it is refused before `/q`
	/// goes in.
	waiting: Arc<AtomicBool>,
	/// When it is time to ask again for the conversations saved for this workspace.
	recents: Recents,
}

impl GuiFrontEnd {
	pub fn new(
		told: Vec<UnboundedSender<ToWindow>>,
		input: mpsc::UnboundedReceiver<Event>,
		own: mpsc::UnboundedSender<Event>,
		setup_needed: Arc<AtomicBool>,
		waiting: Arc<AtomicBool>,
	) -> Self {
		Self {
			told,
			input: Mutex::new(Some(input)),
			own,
			workbench: Workbench::new(),
			context_tokens: 0,
			context_seen: None,
			context_limit: None,
			tick: 0,
			approval_shown: None,
			secret_shown: false,
			setup_needed,
			waiting,
			recents: Recents::new(),
		}
	}

	/// Tell the window. An observer that has gone away is not an error: it is not looking.
	fn tell(&self, message: ToWindow) {
		for window in &self.told {
			let _ = window.unbounded_send(message.clone());
		}
	}

	/// Commit a block to the session the loop is writing for.
	fn commit(&self, item: Item) {
		self.tell(ToWindow::Item {
			session: self.workbench.output_session(),
			item,
		});
	}

	/// The call the active tab waits on, told to the window when it is not the one it was told
	/// about last.
	fn tell_approval(&mut self) {
		let waiting = self.workbench.active_approval().map(ApprovalCard::of);
		let request_id = waiting.as_ref().map(|card| card.request_id);
		self.waiting.store(request_id.is_some(), Ordering::Relaxed);
		if request_id == self.approval_shown {
			return;
		}
		self.approval_shown = request_id;
		self.tell(ToWindow::Approval(waiting));
	}
}

impl FrontEnd for GuiFrontEnd {
	fn spawn_event_reader(&self) -> mpsc::UnboundedReceiver<Event> {
		// A closed channel, for when there is nothing to hand over: the loop reads its end at
		// once, and ends the way it does when its terminal is gone.
		let closed = || mpsc::unbounded_channel::<Event>().1;
		let Ok(mut held) = self.input.lock() else {
			return closed();
		};
		held.take().unwrap_or_else(closed)
	}

	fn step_tick(&mut self) {
		self.tick = self.tick.wrapping_add(1);
	}

	fn idle_frame_due(&mut self) -> bool {
		false
	}

	fn set_context(&mut self, messages: &[Message], limit: Option<usize>) {
		if self.context_seen != Some(messages.len()) {
			self.context_tokens = refinery_compaction::estimate_messages_tokens(messages);
			self.context_seen = Some(messages.len());
		}
		self.context_limit = limit;
	}

	fn handle_resize(&mut self) {}

	fn set_output_session(&mut self, id: SessionId) {
		self.workbench.set_output_session(id);
	}

	fn output_session(&self) -> SessionId {
		self.workbench.output_session()
	}

	fn ensure_output_session(&mut self, id: SessionId) {
		self.workbench.ensure_session(id);
	}

	fn remove_output_session(&mut self, id: SessionId) -> bool {
		self.workbench.remove_session(id)
	}

	fn workbench(&self) -> &Workbench {
		&self.workbench
	}

	fn workbench_mut(&mut self) -> &mut Workbench {
		&mut self.workbench
	}

	fn ring_background_notice(&mut self, _unread: usize) -> Result<()> {
		Ok(())
	}

	fn settle_unread_title(&mut self, _unread: usize) -> Result<()> {
		Ok(())
	}

	fn bell_enabled(&self) -> bool {
		false
	}

	fn set_bell_enabled(&mut self, _enabled: bool) {}

	fn draw(&mut self, _composer: &Composer, status: &StatusSnapshot<'_>) -> Result<()> {
		self.recents.refresh(&self.told, status.turn.is_some());
		let facts = Status::of(status, self.context_tokens, self.context_limit);
		self.tell(ToWindow::Status(Box::new(facts)));
		self.tell_approval();
		if self.secret_shown {
			self.secret_shown = false;
			self.tell(ToWindow::Secret(None));
		}
		Ok(())
	}

	fn draw_boot(&mut self, boot: &BootState, elapsed: std::time::Duration) -> Result<()> {
		let lines =
			text_of_lines(&boot.render_lines(ASKED_WIDTH, SPLASH_HEIGHT, self.tick, elapsed));
		self.tell(ToWindow::Boot(Boot {
			lines,
			ready_in: boot.ready_in(),
			complete: boot.is_complete(),
		}));
		Ok(())
	}

	fn draw_first_run(&mut self, ask: &FirstRun) -> Result<()> {
		// This window cannot choose a model to fetch. It says what the screen says, and answers
		// the way the terminal's Esc does, so the loop ends and prints where `refinery setup`
		// is; the window stays up with the same message.
		let lines = text_of_lines(&ask.render_lines(ASKED_WIDTH, ASK_HEIGHT));
		self.setup_needed.store(true, Ordering::Relaxed);
		self.tell(ToWindow::FirstRun(lines));
		let _ = self.own.send(cancel_key());
		Ok(())
	}

	fn draw_secret(&mut self, ask: &SecretPrompt) -> Result<()> {
		// This window takes no secret yet: the renderer it is drawn by shows a password field
		// as it is typed. The prompt is left unanswered, and the window says to use the terminal.
		let lines = text_of_lines(&ask.render_lines(ASKED_WIDTH, ASK_HEIGHT));
		self.secret_shown = true;
		self.tell(ToWindow::Secret(Some(lines)));
		let _ = self.own.send(cancel_key());
		Ok(())
	}

	fn commit_banner(&mut self, facts: &BannerFacts<'_>) -> Result<()> {
		self.commit(Item::Banner(Banner::of(facts)));
		Ok(())
	}

	fn commit_system_note(
		&mut self,
		title: &str,
		body_lines: Vec<Line<'static>>,
	) -> Result<()> {
		self.commit(Item::Note {
			title: title.to_string(),
			body: text_of_lines(&body_lines),
		});
		Ok(())
	}

	fn commit_note_line(&mut self, title: &str, rest: Vec<Span<'static>>) -> Result<()> {
		self.commit(Item::NoteLine {
			title: title.to_string(),
			rest: crate::items::text_of_spans(&rest),
		});
		Ok(())
	}

	fn commit_error(&mut self, message: &str) -> Result<()> {
		self.commit(Item::Error {
			message: message.to_string(),
		});
		Ok(())
	}

	fn commit_user_prompt(&mut self, prompt: &str) -> Result<()> {
		self.commit(Item::User {
			text: prompt.to_string(),
		});
		Ok(())
	}

	fn commit_reasoning(&mut self, text: &str, verbosity: Verbosity) -> Result<()> {
		if verbosity == Verbosity::Full {
			self.commit(Item::Reasoning {
				text: text.to_string(),
			});
		}
		Ok(())
	}

	fn commit_tool_call(
		&mut self,
		name: &str,
		arguments: &Value,
		_verbosity: Verbosity,
	) -> Result<()> {
		self.commit(Item::ToolCall {
			name: name.to_string(),
			arguments: arguments.to_string(),
		});
		Ok(())
	}

	fn commit_tool_result(
		&mut self,
		name: &str,
		is_error: bool,
		elapsed: Option<std::time::Duration>,
		body_lines: Vec<Line<'static>>,
		_verbosity: Verbosity,
	) -> Result<()> {
		self.commit(Item::ToolResult {
			name: name.to_string(),
			is_error,
			elapsed,
			body: text_of_lines(&body_lines),
		});
		Ok(())
	}

	fn commit_assistant_markdown(&mut self, markdown: &str) -> Result<()> {
		self.commit(Item::Assistant {
			markdown: markdown.to_string(),
		});
		Ok(())
	}

	fn commit_turn_footer(&mut self, footer: TurnFooter<'_>) -> Result<()> {
		self.commit(Item::Footer(TurnFacts::of(footer)));
		Ok(())
	}
}

impl ApprovalCard {
	pub fn of(request: &ApprovalRequest) -> Self {
		let (tool, command, about, remembers) = match &request.subject {
			ApprovalSubject::Shell {
				command,
				cwd,
				timeout_secs,
			} => (
				"shell".to_string(),
				Some(command.clone()),
				vec![format!("in {cwd}, for at most {timeout_secs}s")],
				false,
			),
			ApprovalSubject::Tool { name, summary, .. } => (
				name.clone(),
				None,
				vec![format!("wants to: {summary}")],
				true,
			),
		};
		Self {
			request_id: request.id,
			session_id: request.session_id,
			tool,
			command,
			about,
			remembers,
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use std::time::Instant;

	/// A front-end with a window that is never looked at and a loop that reads nothing, and what
	/// each was told.
	struct Rig {
		told: futures_channel::mpsc::UnboundedReceiver<ToWindow>,
		input: mpsc::UnboundedReceiver<Event>,
		front: GuiFrontEnd,
		setup_needed: Arc<AtomicBool>,
		waiting: Arc<AtomicBool>,
	}

	impl Rig {
		fn new() -> Self {
			let (told_by, told) = futures_channel::mpsc::unbounded::<ToWindow>();
			let (own, input) = mpsc::unbounded_channel::<Event>();
			let setup_needed = Arc::new(AtomicBool::new(false));
			let waiting = Arc::new(AtomicBool::new(false));
			let front = GuiFrontEnd::new(
				vec![told_by],
				input,
				own,
				setup_needed.clone(),
				waiting.clone(),
			);
			let input = front.spawn_event_reader();
			Self {
				told,
				input,
				front,
				setup_needed,
				waiting,
			}
		}

		/// What the window was told since it was last asked, in order.
		fn told(&mut self) -> Vec<ToWindow> {
			let mut heard = Vec::new();
			while let Ok(message) = self.told.try_recv() {
				heard.push(message);
			}
			heard
		}

		/// What the loop read since it was last asked, in order.
		fn read(&mut self) -> Vec<Event> {
			let mut got = Vec::new();
			while let Ok(event) = self.input.try_recv() {
				got.push(event);
			}
			got
		}
	}

	/// A snapshot with nothing running, to draw a frame from.
	fn idle() -> StatusSnapshot<'static> {
		StatusSnapshot {
			workspace: "refinery",
			model: "lfm2.5-1.2b-instruct",
			tool_count: 64,
			message_count: 3,
			verbosity: Verbosity::Compact,
			session_cost: 0.0125,
			max_session_cost_usd: Some(5.0),
			session_unpriced: 0,
			session_tokens: 1_200,
			session_cached_tokens: 800,
			queued_prompts: 0,
			queued_items: &[],
			active_subagents: 0,
			queued_subagents: 0,
			completed_subagents: 0,
			unverified_files: 0,
			turn: None,
		}
	}

	/// The blocks the loop commits are the items the window is told, in the order they were
	/// committed, and the reasoning only at full verbosity.
	#[test]
	fn what_the_loop_commits_is_what_the_window_is_told() {
		let mut rig = Rig::new();
		let front = &mut rig.front;
		front.commit_user_prompt("find the bug").unwrap();
		front
			.commit_reasoning("looking", Verbosity::Compact)
			.expect("told");
		front
			.commit_tool_call(
				"grep",
				&serde_json::json!({ "q": "todo" }),
				Verbosity::Compact,
			)
			.expect("told");
		front
			.commit_tool_result("grep", false, None, Vec::new(), Verbosity::Compact)
			.expect("told");
		front.commit_assistant_markdown("**done**").expect("told");
		front.commit_error("no such file").expect("told");
		front
			.commit_reasoning("looking", Verbosity::Full)
			.expect("told");
		front
			.commit_turn_footer(TurnFooter {
				elapsed: std::time::Duration::from_secs(2),
				..TurnFooter::default()
			})
			.expect("told");
		let kinds: Vec<&str> = rig
			.told()
			.into_iter()
			.map(|message| match message {
				ToWindow::Item { item, .. } => item.kind(),
				other => panic!("a frame was not drawn: {other:?}"),
			})
			.collect();
		assert_eq!(
			kinds,
			[
				"user",
				"tool_call",
				"tool_result",
				"assistant",
				"error",
				"reasoning",
				"footer"
			]
		);
	}

	/// A frame tells the window the status, and a call that waits is told once, until it is gone.
	#[test]
	fn a_frame_tells_the_status_and_the_call_that_waits() {
		let mut rig = Rig::new();
		rig.front
			.draw(&Composer::default(), &idle())
			.expect("drawn");
		assert!(matches!(rig.told()[..], [ToWindow::Status(_)]));

		let session = rig.front.workbench().active_id();
		rig.front.workbench_mut().push_approval(ApprovalRequest {
			id: 3,
			session_id: session,
			subject: ApprovalSubject::Shell {
				command: "cargo test".into(),
				cwd: "/tmp/x".into(),
				timeout_secs: 60,
			},
			since: Instant::now(),
		});
		rig.front
			.draw(&Composer::default(), &idle())
			.expect("drawn");
		let told = rig.told();
		let card = match told.as_slice() {
			[ToWindow::Status(_), ToWindow::Approval(Some(card))] => card,
			other => panic!("the call was not told as it is: {other:?}"),
		};
		assert_eq!(card.tool, "shell");
		assert_eq!(
			card.command.as_deref(),
			Some("cargo test"),
			"the command is on its own"
		);
		assert_eq!(card.about, ["in /tmp/x, for at most 60s"]);
		assert!(!card.remembers, "a shell command asks every time");
		assert!(rig.waiting.load(Ordering::Relaxed));

		rig.front
			.draw(&Composer::default(), &idle())
			.expect("drawn");
		assert!(matches!(rig.told()[..], [ToWindow::Status(_)]), "told once");

		rig.front.workbench_mut().resolve_approval(session, 3);
		rig.front
			.draw(&Composer::default(), &idle())
			.expect("drawn");
		assert!(matches!(
			rig.told()[..],
			[ToWindow::Status(_), ToWindow::Approval(None)]
		));
		assert!(!rig.waiting.load(Ordering::Relaxed));
	}

	/// The loop's event reader is handed over once; what is left for a second asking is a channel
	/// that has already ended, so the loop ends the way it does when its terminal is gone.
	#[test]
	fn the_loop_takes_its_events_from_one_reader() {
		let mut rig = Rig::new();
		assert!(rig.read().is_empty(), "and nothing was sent");
		let mut again = rig.front.spawn_event_reader();
		assert!(
			again.try_recv().is_err(),
			"the second asking reads an ended channel"
		);
	}

	/// The first-run screen cannot be answered from the window: it says what the screen says,
	/// answers the way Esc does, and notes that the window is to stay up for it.
	#[test]
	fn the_first_run_screen_is_left_with_escape_and_the_window_kept() {
		let mut rig = Rig::new();
		rig.front
			.draw_first_run(&FirstRun::new(Vec::new()))
			.expect("drawn");
		assert!(rig.setup_needed.load(Ordering::Relaxed));
		assert!(
			matches!(rig.told().as_slice(), [ToWindow::FirstRun(lines)] if !lines.is_empty()),
			"the screen's lines are what the window is given"
		);
		assert!(matches!(
			rig.read()[..],
			[Event::Key(key)] if key.code == crossterm::event::KeyCode::Esc
		));
	}

	/// A secret is not typed into this window: the prompt is left unanswered the moment it is
	/// shown, and the next frame says the asking is over.
	#[test]
	fn a_secret_is_left_unanswered() {
		let mut rig = Rig::new();
		rig.front
			.draw_secret(&SecretPrompt::new(
				"the key",
				vec!["paste it".into()],
				"OPENAI_API_KEY",
			))
			.expect("drawn");
		let told = rig.told();
		let [ToWindow::Secret(Some(lines))] = told.as_slice() else {
			panic!("the prompt was not told as it is: {told:?}");
		};
		assert!(
			lines.iter().any(|line| line.contains("the key")),
			"the screen's lines say what is asked: {lines:?}"
		);
		assert!(matches!(
			rig.read()[..],
			[Event::Key(key)] if key.code == crossterm::event::KeyCode::Esc
		));
		rig.front
			.draw(&Composer::default(), &idle())
			.expect("drawn");
		assert!(matches!(
			rig.told()[..],
			[ToWindow::Status(_), ToWindow::Secret(None)]
		));
	}

	/// The splash is told as the lines the terminal draws from it.
	#[test]
	fn the_splash_is_told_as_its_lines() {
		let mut rig = Rig::new();
		let boot = BootState::new(
			"lfm2.5-1.2b-instruct".into(),
			"local".into(),
			"refinery".into(),
			&[],
		);
		rig.front
			.draw_boot(&boot, std::time::Duration::from_millis(300))
			.expect("drawn");
		match rig.told().as_slice() {
			[ToWindow::Boot(splash)] => {
				assert!(!splash.lines.is_empty());
				assert!(!splash.complete, "the session has only just started");
			}
			other => panic!("the splash was not told as it is: {other:?}"),
		}
	}
}
