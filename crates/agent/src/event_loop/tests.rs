use super::*;

use std::time::Duration;

use crossterm::event::{KeyCode, KeyEvent};
use ratatui::text::{Line, Span};
use serde_json::Value;
use tokio::sync::mpsc;

use refinery_catalog::ToolRegistry;
use refinery_models::machine::Machine;
use refinery_models::models::Kind;
use refinery_tools::approval::{
	ApprovalEvent, pending_approvals, request_shell_approval, set_approval_listener,
	subscribe_approvals,
};
use refinery_tui::{
	BannerFacts, BootState, Composer, FirstRun, FrontEnd, Offer, SecretPrompt, SessionId,
	StatusSnapshot, TurnFooter, Verbosity, Workbench,
};
use rig::message::Message;

fn ids(offers: &[Offer]) -> Vec<&str> {
	offers.iter().map(|offer| offer.id.as_str()).collect()
}

/// A machine whose memory could not be read, so no offer is judged against it and every blurb
/// is the model's own: the offers' order and ticks are this test's business, not the fit.
const UNREAD: Machine = Machine {
	memory: 0,
	free_disk: 0,
};

#[test]
fn the_first_run_offers_what_is_not_here_and_one_chat_model_answers() {
	let offers = offers_of(|_| false, UNREAD);
	assert_eq!(
		ids(&offers),
		[
			"lfm2.5-1.2b-instruct",
			"qwen3-1.7b",
			"llama-3.2-3b-instruct",
			"qwen3-4b",
			"lfm2.5-vl-450m",
			"sd-turbo"
		]
	);
	// The chat models are one choice: the first is ticked, and it is the one that answers.
	assert_eq!(
		offers
			.iter()
			.map(|offer| offer.exclusive)
			.collect::<Vec<_>>(),
		[true, true, true, true, false, false]
	);
	// The one that reads pictures starts ticked beside it; drawing waits to be asked for.
	assert_eq!(
		offers.iter().map(|offer| offer.ticked).collect::<Vec<_>>(),
		[true, false, false, false, true, false]
	);
	assert_eq!(offers[4].bytes, 902_225_610);
	assert_eq!(offers[5].blurb, "draws pictures");
	// What is here already is not offered again, and with a chat model here none is offered.
	assert_eq!(
		ids(&offers_of(|model| model.kind == Kind::Chat, UNREAD)),
		["lfm2.5-vl-450m", "sd-turbo"]
	);
	// With another chat model here, the smallest that is not here starts ticked.
	let some = offers_of(|model| model.id == "qwen3-4b", UNREAD);
	assert_eq!(
		ids(&some),
		[
			"lfm2.5-1.2b-instruct",
			"qwen3-1.7b",
			"llama-3.2-3b-instruct",
			"lfm2.5-vl-450m",
			"sd-turbo"
		]
	);
	assert_eq!(
		some.iter().map(|offer| offer.ticked).collect::<Vec<_>>(),
		[true, false, false, true, false]
	);
	assert!(offers_of(|_| true, UNREAD).is_empty());
}

#[test]
fn the_local_provider_is_named_for_the_model_that_answers() {
	// The spec has one name, the catalogue's first chat model; what the card and the status line
	// say is the answering model's own title, as the lists give it.
	assert_eq!(model_label(&ModelSpec::Local), models::answering().title);
	// A hosted model is named by its spec, as before.
	assert_eq!(model_label(&ModelSpec::Kimi), ModelSpec::Kimi.as_str());
}

/// The loop's own builders, without the boot: a configuration read from a string, a lazy
/// registry that connects to no server, and the agent those build. Nothing is contacted and
/// no key is read; the tests below never reach the model, so the value only has to exist.
fn bare_loop() -> AgentLoop {
	let env = Env::from_toml_str("provider = \"local\"").expect("a local configuration");
	let registry = ToolRegistry::new_lazy(&[]);
	let active_model = env.model.clone();
	let agent = build_with_live_prompt(&env, &active_model, &registry);
	AgentLoop {
		env,
		recovery_report: None,
		active_model,
		agent,
		registry,
		local_server: None,
	}
}

/// A front-end that answers the loop with nothing on screen: a `Workbench` for the state
/// methods, and a note of every method the loop asked for. It is the test's stand-in for the
/// terminal, and the proof that the input path runs without one.
struct Recorder {
	workbench: Workbench,
	/// Every method the loop called, oldest first.
	calls: Vec<&'static str>,
}

impl Recorder {
	fn new() -> Self {
		Self {
			workbench: Workbench::new(),
			calls: Vec::new(),
		}
	}

	/// Whether the loop asked for this method and got nothing refused.
	fn saw(&self, call: &str) -> bool {
		self.calls.contains(&call)
	}
}

impl FrontEnd for Recorder {
	fn spawn_event_reader(&self) -> mpsc::UnboundedReceiver<Event> {
		// The sender is dropped at once, so a receiver would read end-of-stream.
		mpsc::unbounded_channel().1
	}

	fn step_tick(&mut self) {
		self.calls.push("step_tick");
	}

	fn idle_frame_due(&mut self) -> bool {
		false
	}

	fn set_context(&mut self, _messages: &[Message], _limit: Option<usize>) {
		self.calls.push("set_context");
	}

	fn handle_resize(&mut self) {
		self.calls.push("handle_resize");
	}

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
		self.calls.push("ring_background_notice");
		Ok(())
	}

	fn settle_unread_title(&mut self, _unread: usize) -> Result<()> {
		self.calls.push("settle_unread_title");
		Ok(())
	}

	fn bell_enabled(&self) -> bool {
		true
	}

	fn set_bell_enabled(&mut self, _enabled: bool) {
		self.calls.push("set_bell_enabled");
	}

	fn draw(&mut self, _composer: &Composer, _status: &StatusSnapshot<'_>) -> Result<()> {
		self.calls.push("draw");
		Ok(())
	}

	fn draw_boot(&mut self, _boot: &BootState, _elapsed: Duration) -> Result<()> {
		self.calls.push("draw_boot");
		Ok(())
	}

	fn draw_first_run(&mut self, _ask: &FirstRun) -> Result<()> {
		self.calls.push("draw_first_run");
		Ok(())
	}

	fn draw_secret(&mut self, _ask: &SecretPrompt) -> Result<()> {
		self.calls.push("draw_secret");
		Ok(())
	}

	fn commit_banner(&mut self, _facts: &BannerFacts<'_>) -> Result<()> {
		self.calls.push("commit_banner");
		Ok(())
	}

	fn commit_system_note(
		&mut self,
		_title: &str,
		_body_lines: Vec<Line<'static>>,
	) -> Result<()> {
		self.calls.push("commit_system_note");
		Ok(())
	}

	fn commit_note_line(&mut self, _title: &str, _rest: Vec<Span<'static>>) -> Result<()> {
		self.calls.push("commit_note_line");
		Ok(())
	}

	fn commit_error(&mut self, _message: &str) -> Result<()> {
		self.calls.push("commit_error");
		Ok(())
	}

	fn commit_user_prompt(&mut self, _prompt: &str) -> Result<()> {
		self.calls.push("commit_user_prompt");
		Ok(())
	}

	fn commit_reasoning(&mut self, _text: &str, _verbosity: Verbosity) -> Result<()> {
		self.calls.push("commit_reasoning");
		Ok(())
	}

	fn commit_tool_call(
		&mut self,
		_name: &str,
		_arguments: &Value,
		_verbosity: Verbosity,
	) -> Result<()> {
		self.calls.push("commit_tool_call");
		Ok(())
	}

	fn commit_tool_result(
		&mut self,
		_name: &str,
		_is_error: bool,
		_elapsed: Option<Duration>,
		_body_lines: Vec<Line<'static>>,
		_verbosity: Verbosity,
	) -> Result<()> {
		self.calls.push("commit_tool_result");
		Ok(())
	}

	fn commit_assistant_markdown(&mut self, _markdown: &str) -> Result<()> {
		self.calls.push("commit_assistant_markdown");
		Ok(())
	}

	fn commit_turn_footer(&mut self, _footer: TurnFooter<'_>) -> Result<()> {
		self.calls.push("commit_turn_footer");
		Ok(())
	}
}

/// A paste and then Enter, through the terminal-event arm, end as a submitted prompt: the
/// composer takes the paste, Enter submits it, and the prompt machinery holds it for the next
/// turn — which is the loop's own answer while a model switch waits, the one way to prove a
/// submission with no model behind it. This is the path the window feeds its text through.
#[tokio::test]
async fn a_paste_then_enter_through_the_terminal_arm_ends_as_a_submitted_prompt() {
	let agent = bare_loop();
	let mut front = Recorder::new();
	let mut sessions = vec![session::SessionState::new(
		session::MAIN_SESSION_ID,
		"main",
		Verbosity::Compact,
	)];
	// A history behind the prompt keeps the first-prompt memory read out of the path.
	sessions[0].messages.push(Message::user("an earlier turn"));
	let mut state = state::LoopState::new(Vec::new());
	state.pending_model_switch = Some(agent.active_model.clone());
	let mut turns: Vec<SessionTurn<'_>> = Vec::new();

	handle_term_event(
		&agent,
		Event::Paste("hello".to_string()),
		&mut front,
		&mut sessions,
		&mut turns,
		&mut state,
	)
	.await
	.expect("the paste is taken");
	handle_term_event(
		&agent,
		Event::Key(KeyEvent::from(KeyCode::Enter)),
		&mut front,
		&mut sessions,
		&mut turns,
		&mut state,
	)
	.await
	.expect("the Enter is taken");

	assert!(
		sessions[0].composer.is_empty(),
		"the text left the composer"
	);
	assert_eq!(
		sessions[0]
			.queued_prompts
			.iter()
			.map(String::as_str)
			.collect::<Vec<_>>(),
		["hello"],
		"the paste and the Enter ended as one submitted prompt"
	);
	assert!(!front.saw("commit_error"), "nothing on the way went wrong");
}

/// A call waiting in the workbench is answered by `y`, the key the terminal's keys produce,
/// through the terminal-event arm, and the answer resolves through the broker: the held wait
/// comes back resolved, the broker holds nothing waiting, and the loop was not told of a
/// refusal. That the decision the workbench routes `y` to is Approval is its own crate's
/// test; here the resolution itself is the proof.
#[tokio::test]
async fn a_y_answers_a_waiting_call_through_the_broker() {
	let agent = bare_loop();
	let mut front = Recorder::new();
	let mut sessions = vec![session::SessionState::new(
		session::MAIN_SESSION_ID,
		"main",
		Verbosity::Compact,
	)];
	let mut state = state::LoopState::new(Vec::new());
	let mut turns: Vec<SessionTurn<'_>> = Vec::new();

	// The wiring the loop's setup makes: the broker takes no request without a listener and
	// a subscriber, and the inbox hands what it announces to the workbench.
	let mut approval_rx = subscribe_approvals();
	set_approval_listener(true);
	let wait = request_shell_approval(
		session::MAIN_SESSION_ID,
		"ls -la".to_string(),
		".".to_string(),
		30,
	)
	.expect("the broker takes the request");
	let Ok(ApprovalEvent::Requested(request)) = approval_rx.recv().await else {
		panic!("the broker announced the request");
	};
	inbox::approval(
		Ok(ApprovalEvent::Requested(request)),
		&mut front,
		&mut state,
	);
	assert!(
		front.workbench().active_approval().is_some(),
		"the call waits in the tab"
	);

	// `y` is the first key this workbench has seen, so it stands on its own.
	let answered = handle_term_event(
		&agent,
		Event::Key(KeyEvent::from(KeyCode::Char('y'))),
		&mut front,
		&mut sessions,
		&mut turns,
		&mut state,
	)
	.await
	.expect("the key is taken");

	assert!(!answered, "an answer does not end the session");
	assert!(
		front.workbench().active_approval().is_none(),
		"the workbench let the call go"
	);
	assert!(
		wait.wait().await.is_ok(),
		"the held wait resolves through the broker"
	);
	assert!(pending_approvals().is_empty(), "nothing is left waiting");
	assert!(
		!front.saw("commit_error"),
		"the answer was not refused on the way"
	);
	// The listener goes down the way the session's shutdown does, so the broker is left as
	// it was found.
	set_approval_listener(false);
}
