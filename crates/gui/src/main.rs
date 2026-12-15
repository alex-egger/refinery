//! The window binary: the TLS provider first, then the loop on a thread of its own and the
//! window on this one.
//!
//! With no arguments it is what `refinery <state>` is: a session opens, and the commands given
//! on the command line are run once it is up. `--smoke` shows the page with a sample
//! conversation, a stage at a time, and closes by itself. `--drive <file>` opens a session that
//! a file drives, for a check with nobody at the window (`crates/gui/src/drive.rs`).
//!
//! Closing the window ends the session: what is left here sends what the terminal's own keys
//! send, and the loop's thread ends the process once it has put everything away.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use crossterm::event::Event;
use dioxus_native::{Config, LogicalSize, WindowAttributes};
use futures_channel::mpsc::{UnboundedReceiver, UnboundedSender};
use tokio::sync::mpsc;

use refinery_gui::drive;
use refinery_gui::front::GuiFrontEnd;
use refinery_gui::items::{Banner, Item, TurnFacts};
use refinery_gui::link::{
	self, Acting, ApprovalCard, Boot, Hands, InputSender, Saved, ToWindow, cancel, quit,
};
use refinery_gui::page;
use refinery_gui::status::{Live, RunningTool, Status, Turn};
use refinery_gui::{DRIVEN, SMOKE};
use refinery_tui::{FrontEnd, Verbosity};

/// What the binary was asked to do.
#[derive(Debug, PartialEq, Eq)]
enum Asked {
	/// Show the page with a sample conversation, a stage at a time, and close by itself.
	Smoke,
	/// Open a session.
	Session {
		/// The file whose steps are taken at the window once it is open, when one was named.
		drive_file: Option<String>,
		/// The slash commands the session runs once it is up.
		commands: Vec<String>,
	},
}

const USAGE: &str = "usage: refinery-gui [--smoke | --drive <file>] [command ...]

  refinery-gui              a session, the way `refinery` opens one
  refinery-gui /status      the same, with /status run once the session is up
  refinery-gui --smoke      the page with a sample conversation; closes by itself
  refinery-gui --drive FILE a session that the file's steps drive, for a check with nobody there";

/// How long the loop is given to end once the window is closed.
const SHUT_DOWN: Duration = Duration::from_secs(20);

/// How often the page is nudged to look at its clocks while something runs.
const TICK: Duration = Duration::from_millis(500);

fn main() {
	refinery_base::install_tls_provider();
	let arguments: Vec<String> = std::env::args().skip(1).collect();
	if arguments
		.iter()
		.any(|argument| argument == "-h" || argument == "--help")
	{
		println!("{USAGE}");
		return;
	}
	let asked = match parse(arguments) {
		Ok(asked) => asked,
		Err(said) => {
			eprintln!("refinery-gui: {said}\n{USAGE}");
			std::process::exit(2);
		}
	};
	SMOKE.store(asked == Asked::Smoke, Ordering::Relaxed);

	let (told_by, told) = futures_channel::mpsc::unbounded::<ToWindow>();
	let (input, read) = mpsc::unbounded_channel::<Event>();
	let config: Vec<Box<dyn std::any::Any>> =
		vec![Box::new(Config::new().with_window_attributes(window()))];
	match asked {
		Asked::Smoke => {
			thread::spawn(move || smoke(told_by));
			link::hand_over(link::WindowEnds {
				told,
				input: input.clone(),
			});
			dioxus_native::launch_cfg(page::app, Vec::new(), config);
		}
		Asked::Session {
			drive_file,
			commands,
		} => session(drive_file, commands, told_by, told, read, input, config),
	}
}

/// The command line. `--smoke` is on its own; `--drive` takes the file after it.
fn parse(arguments: Vec<String>) -> Result<Asked, String> {
	let mut drive_file = None;
	let mut commands = Vec::new();
	let mut rest = arguments.into_iter();
	while let Some(argument) = rest.next() {
		match argument.as_str() {
			"--smoke" if drive_file.is_none() && commands.is_empty() => {
				return Ok(Asked::Smoke);
			}
			"--drive" => {
				let Some(file) = rest.next() else {
					return Err("--drive needs the file it reads".to_string());
				};
				if drive_file.replace(file).is_some() {
					return Err("--drive was given twice".to_string());
				}
			}
			argument if argument.starts_with("--drive=") => {
				let file = &argument["--drive=".len()..];
				if file.is_empty() {
					return Err("--drive needs the file it reads".to_string());
				}
				if drive_file.replace(file.to_string()).is_some() {
					return Err("--drive was given twice".to_string());
				}
			}
			argument if argument.starts_with("--") => {
				return Err(format!("unknown argument {argument}"));
			}
			command => commands.push(command.to_string()),
		}
	}
	Ok(Asked::Session {
		drive_file,
		commands,
	})
}

/// The window: its name, the size it asks to open at, and the smallest it is useful at.
fn window() -> WindowAttributes {
	WindowAttributes::default()
		.with_title("refinery")
		.with_surface_size(LogicalSize::new(1100.0, 760.0))
		.with_min_surface_size(LogicalSize::new(620.0, 480.0))
}

/// The session: the loop on a thread, a driver when a file was named, a ticker, the window here.
fn session(
	drive_file: Option<String>,
	commands: Vec<String>,
	told_by: UnboundedSender<ToWindow>,
	told: UnboundedReceiver<ToWindow>,
	read: mpsc::UnboundedReceiver<Event>,
	input: InputSender,
	config: Vec<Box<dyn std::any::Any>>,
) {
	let waiting = Arc::new(AtomicBool::new(false));
	let setup_needed = Arc::new(AtomicBool::new(false));

	// The page's channel is one the loop tells; a driven run listens on another of its own.
	let mut listeners = vec![told_by.clone()];
	DRIVEN.store(drive_file.is_some(), Ordering::Relaxed);
	if let Some(file) = drive_file {
		let steps = match std::fs::read_to_string(&file) {
			Ok(text) => drive::parse(&text).map_err(|said| format!("{file}: {said}")),
			Err(error) => Err(format!("{file}: {error}")),
		};
		let steps = match steps {
			Ok(steps) => steps,
			Err(said) => {
				eprintln!("refinery-gui: {said}");
				std::process::exit(2);
			}
		};
		let (driver_by, driver_told) = futures_channel::mpsc::unbounded::<ToWindow>();
		listeners.push(driver_by);
		// What the steps do at the window itself goes to the page, which says whether it had what
		// each takes: two channels, left for the page here.
		let (asking, asked) = futures_channel::mpsc::unbounded::<Hands>();
		let (done, done_with) = std::sync::mpsc::channel();
		link::hand_acting(Acting { told: asked, done });
		let driven = input.clone();
		let shown = told_by.clone();
		thread::spawn(move || {
			drive::run(&steps, driver_told, driven, shown, asking, done_with)
		});
	}

	// Nothing runs while the session is idle, so nothing would move what says how long
	// something has been running.
	let ticked = told_by.clone();
	thread::spawn(move || {
		loop {
			thread::sleep(TICK);
			if ticked.unbounded_send(ToWindow::Tick).is_err() {
				return;
			}
		}
	});

	// The loop, with its runtime and its front-end, on a thread: the window needs this one.
	let speaking = listeners;
	let own = input.clone();
	let watched = waiting.clone();
	let kept = setup_needed.clone();
	thread::spawn(move || {
		let front_end = GuiFrontEnd::new(speaking, read, own, kept, watched);
		let result = refinery_agent::AgentLoop::run_with_front_end(commands, || {
			Ok(Box::new(front_end) as Box<dyn FrontEnd>)
		});
		// The loop has ended, and with it the session. The process goes with it, unless the
		// window has something left to say: the first-run screen's message stays up.
		if setup_needed.load(Ordering::Relaxed) {
			return;
		}
		match result {
			Ok(()) => std::process::exit(0),
			Err(error) => {
				eprintln!("refinery-gui: {error}");
				std::process::exit(1);
			}
		}
	});

	link::hand_over(link::WindowEnds {
		told,
		input: input.clone(),
	});
	dioxus_native::launch_cfg(page::app, Vec::new(), config);
	close(&input, &waiting);
}

/// The window is closed: end the session as its own keys do. A call that waits takes every key
/// but its answers, so it is refused first; then `/q` goes in, and the loop is left to put
/// everything away. It ends the process when it has.
fn close(input: &InputSender, waiting: &AtomicBool) {
	for _ in 0..5 {
		if input.is_closed() || !waiting.load(Ordering::Relaxed) {
			break;
		}
		cancel(input);
		thread::sleep(link::SETTLE);
	}
	if quit(input) {
		let deadline = Instant::now() + SHUT_DOWN;
		while !input.is_closed() && Instant::now() < deadline {
			thread::sleep(Duration::from_millis(50));
		}
		if !input.is_closed() {
			eprintln!(
				"refinery-gui: the session did not end in {}s; it is left as it is",
				SHUT_DOWN.as_secs()
			);
		}
	}
}

/// The sample conversation of a smoke run: a splash, a session that opens, a turn that runs a
/// tool and asks first, a secret asked for, and a machine with no model. A stage at a time,
/// each said on standard output once it is sent; then the process ends well.
fn smoke(told_by: UnboundedSender<ToWindow>) {
	for (number, stage) in stages().into_iter().enumerate() {
		for message in stage {
			if told_by.unbounded_send(message).is_err() {
				// The window is gone: nothing is left to show anything to.
				std::process::exit(1);
			}
		}
		println!("refinery-gui: smoke: stage {} sent", number + 1);
		thread::sleep(Duration::from_millis(1000));
	}
	thread::sleep(Duration::from_millis(1000));
	std::process::exit(0);
}

fn stages() -> Vec<Vec<ToWindow>> {
	let item = |item| ToWindow::Item { session: 0, item };
	let status = |turn: Option<Turn>| {
		ToWindow::Status(Box::new(Status {
			workspace: "refinery".into(),
			model: "kimi-k3.1-pro".into(),
			tool_count: 64,
			message_count: 5,
			verbosity: Verbosity::Compact,
			session_cost: 0.0125,
			max_session_cost_usd: Some(5.0),
			session_tokens: 1_200,
			session_cached_tokens: 800,
			turn,
			context_tokens: 900,
			context_limit: Some(2_000),
			..Default::default()
		}))
	};
	let turn = |live, tools: Vec<RunningTool>| Turn {
		started_at: Instant::now(),
		phase: "thinking".into(),
		live,
		active_tools: tools,
		streamed_chars: 11,
		step: 1,
		max_steps: 12,
	};
	let tool = || RunningTool {
		id: "call-1".into(),
		name: "shell".into(),
		started_at: Instant::now(),
	};
	let saved = |id: i64, title: &str, turns: i64, when: &str| Saved {
		id,
		title: title.into(),
		mode: String::new(),
		turns,
		tokens: 41_211,
		cost_usd: 0.1832,
		updated_at: when.into(),
	};
	vec![
		// The splash, alone.
		vec![ToWindow::Boot(Boot {
			lines: vec![
				"refinery 0.1.0 · refinery".into(),
				"kimi-k3.1-pro through openai-compatible · 127.0.0.1".into(),
				"the session is starting".into(),
			],
			ready_in: Some(Duration::from_secs(2)),
			complete: false,
		})],
		// The session opens, and the side lists what was saved before.
		vec![
			status(None),
			ToWindow::Recents(vec![
				saved(3, "Why the gate is red on rsdk-v1", 6, "2026-12-14T15:37:00Z"),
				saved(
					2,
					"A conversation with a title long enough to be cut in the side",
					14,
					"2026-12-14T11:02:00Z",
				),
				saved(1, "how is dioxus blitz coming along", 3, "2026-12-13T22:48:00Z"),
			]),
			item(Item::Banner(Banner {
				version: "0.1.0".into(),
				workspace: "refinery".into(),
				model: "kimi-k3.1-pro".into(),
				provider: "openai-compatible".into(),
				endpoint: "127.0.0.1".into(),
				native_tool_count: 61,
				total_tool_count: 64,
				mcp_connected: vec![("context7".into(), 3)],
				warnings: Vec::new(),
				boot_elapsed: Duration::from_millis(900),
			})),
			item(Item::Note {
				title: "permissions".into(),
				body: vec![
					"in this tab every tool asks before it runs".into(),
					"a read, a write, a command, another agent".into(),
				],
			}),
			item(Item::NoteLine {
				title: "convoy state".into(),
				rest: "fresh · 0 convoys · /convoy list".into(),
			}),
		],
		// A prompt, and the model thinking.
		vec![
			item(Item::User {
				text: "Run the tests and tell me what fails".into(),
			}),
			status(Some(turn(
				Live::Reasoning {
					text: "The tests are run with cargo. That is the shell.".into(),
				},
				Vec::new(),
			))),
		],
		// A call that waits.
		vec![
			item(Item::Reasoning {
				text: "The tests are run with cargo. That is the shell.".into(),
			}),
			item(Item::ToolCall {
				name: "shell".into(),
				arguments: r#"{"command":"cargo test --workspace --locked","cwd":".","timeout_secs":300}"#.into(),
			}),
			status(Some(turn(Live::None, Vec::new()))),
			ToWindow::Approval(Some(ApprovalCard {
				request_id: 1,
				session_id: 0,
				tool: "shell".into(),
				command: Some("cargo test --workspace --locked".into()),
				about: vec!["in ., for at most 300s".into()],
				remembers: false,
			})),
		],
		// The answer was once: the tool runs, and gives back more than is shown at first.
		vec![
			ToWindow::Approval(None),
			status(Some(turn(Live::None, vec![tool()]))),
		],
		vec![
			item(Item::ToolResult {
				name: "shell".into(),
				is_error: false,
				elapsed: Some(Duration::from_millis(20_400)),
				body: (0..22)
					.map(|n| format!("test result: ok. {n} passed; 0 failed; 0 ignored"))
					.collect(),
			}),
			status(Some(turn(
				Live::Text {
					markdown: "All **1,699 tests pass**, and nothing fai".into(),
				},
				Vec::new(),
			))),
		],
		// The reply, and the turn's closing line.
		vec![
			item(Item::Assistant {
				markdown: "All **1,699 tests pass**, and nothing fails.".into(),
			}),
			item(Item::Footer(TurnFacts {
				elapsed: Duration::from_secs(21),
				total_tokens: Some(12_345),
				turn_cost: Some(0.0031),
				..TurnFacts::default()
			})),
			status(None),
		],
		// What goes wrong is not read past.
		vec![
			item(Item::User {
				text: "And the musl build?".into(),
			}),
			item(Item::Error {
				message: "llm request error: the provider closed the stream before its end".into(),
			}),
			item(Item::Footer(TurnFacts {
				elapsed: Duration::from_millis(840),
				note: Some("the turn was cut by the reply deadline".into()),
				..TurnFacts::default()
			})),
		],
		// A reply that is Markdown, whole on the screen.
		vec![
			item(Item::User {
				text: "And what does the window's renderer support?".into(),
			}),
			item(Item::Assistant {
				markdown: SAMPLE_MARKDOWN.into(),
			}),
			item(Item::Footer(TurnFacts {
				elapsed: Duration::from_millis(9_600),
				total_tokens: Some(2_311),
				turn_cost: Some(0.0007),
				..TurnFacts::default()
			})),
			status(None),
		],
		// A secret is asked for, and not taken here.
		vec![ToWindow::Secret(Some(vec![
			"the key for openai".into(),
			"paste it here".into(),
		]))],
		vec![
			ToWindow::Secret(None),
			item(Item::NoteLine {
				title: "memory".into(),
				rest: "0 notes for this workspace · /memory lists them".into(),
			}),
			ToWindow::Recents(vec![
				saved(4, "Run the tests and tell me what fails", 2, "2026-12-14T16:40:00Z"),
				saved(3, "Why the gate is red on rsdk-v1", 6, "2026-12-14T15:37:00Z"),
				saved(
					2,
					"A conversation with a title long enough to be cut in the side",
					14,
					"2026-12-14T11:02:00Z",
				),
			]),
		],
		vec![ToWindow::FirstRun(vec![
			"no model can answer on this machine yet".into(),
			"run `refinery setup` in a terminal".into(),
		])],
	]
}

/// What the sample's turn is answered with: the Markdown a model writes.
const SAMPLE_MARKDOWN: &str = r#"Most of it, and all of what a conversation needs.

- **Flexbox and grid**, borders, radii, and every way of writing a colour
- `:hover` and `:focus-within` in a stylesheet, with transitions
- inline SVG, `box-shadow`, and `linear-gradient`

| part | state |
|---|---|
| layout | Taffy 0.16 |
| style | Stylo 0.24 |
| text | Parley 0.13 |

```rust
launch_cfg(page::app, Vec::new(), config);
```

> A placeholder in a text field is not drawn, so the page draws its own.
"#;

#[cfg(test)]
mod tests {
	use super::*;

	fn commands(arguments: &[&str]) -> Asked {
		parse(
			arguments
				.iter()
				.map(|argument| argument.to_string())
				.collect(),
		)
		.expect("the command line is well formed")
	}

	#[test]
	fn nothing_named_opens_a_session_with_nothing_to_run() {
		assert_eq!(
			commands(&[]),
			Asked::Session {
				drive_file: None,
				commands: Vec::new(),
			}
		);
	}

	#[test]
	fn what_is_left_after_the_switches_is_what_the_session_runs() {
		assert_eq!(
			commands(&["--drive", "steps.txt", "/status", "/model x"]),
			Asked::Session {
				drive_file: Some("steps.txt".into()),
				commands: vec!["/status".into(), "/model x".into()],
			}
		);
		assert_eq!(
			commands(&["--drive=steps.txt"]),
			Asked::Session {
				drive_file: Some("steps.txt".into()),
				commands: Vec::new(),
			}
		);
	}

	#[test]
	fn smoke_is_a_run_of_its_own() {
		assert_eq!(commands(&["--smoke"]), Asked::Smoke);
	}

	#[test]
	fn a_switch_that_is_unknown_or_incomplete_is_said() {
		let said = |arguments: &[&str]| {
			parse(
				arguments
					.iter()
					.map(|argument| argument.to_string())
					.collect(),
			)
			.expect_err("not well formed")
		};
		assert_eq!(said(&["--fly"]), "unknown argument --fly");
		assert_eq!(said(&["--drive"]), "--drive needs the file it reads");
		assert_eq!(said(&["--drive="]), "--drive needs the file it reads");
		assert_eq!(
			said(&["--drive", "a", "--drive", "b"]),
			"--drive was given twice"
		);
	}

	#[test]
	fn the_sample_walks_from_the_splash_to_the_first_run_screen() {
		let stages = stages();
		let first = matches!(&stages[0][0], ToWindow::Boot(_));
		let last = matches!(&stages[stages.len() - 1][0], ToWindow::FirstRun(_));
		assert!(
			first && last,
			"it opens on the splash and ends on the first-run screen"
		);
	}
}
