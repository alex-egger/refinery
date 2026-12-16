//! `refinery`'s command line.
//!
//! With no command, `refinery` opens the terminal UI. `refinery <state>` opens it in a state:
//! a state is a short list of slash commands the session pre-runs once the UI is up, which is
//! what `/swarm`, `/wargame`, `/build` and `/design` do when they are typed. The two chain
//! states — `refinery kill-chain` and `refinery build-chain` — open a tab of the analyst's own
//! and put it in session there. Every state takes the same two utilities — `--model <id>`
//! switches the session's model as it opens, and `--dry-run` prints what would be pre-run and
//! exits — and the flags of its own. The wargame state is the one exception: its `--model` names
//! the model the whole game runs on, a choice the game makes rather than the session, because
//! `local` switches where a game's leaves are answered and the session's own `/model` cannot.
//!
//! The two commands that used to sit where the states now are keep their work under flags:
//! `refinery swarm --headless '<json>'` (or `refinery headless '<json>'`) is the JSON control
//! facade for swarms, and `refinery wargame --list|--show|--export` reads the games a run
//! kept. Every other command keeps the arguments and the parser it had.

use std::{io::Write, process::ExitCode};

use clap::{ArgGroup, Args, CommandFactory, Parser, Subcommand};

use crate::AgentLoop;
use refinery_base::Error;
use refinery_base::error::Context as _;
use refinery_legacy_matrix_wargame::scenario::MAX_TURNS;

/// The command line: what `refinery` is asked to do when it starts.
#[derive(Debug, Parser)]
#[command(
	name = "refinery",
	version,
	propagate_version = true,
	about = "A coding-agent harness: a terminal UI over a streaming agent, with swarms, wargames and a memory file",
	long_about = "A coding-agent harness: a terminal UI over a streaming agent, with swarms, wargames and a memory file.\n\nWith no command the terminal UI opens. `refinery <state>` opens it in a state — swarm, wargame, build, design, kill-chain or build-chain — which pre-runs that state's slash commands once the UI is up. Every command takes `--help`, and `refinery help <command>` prints the same page."
)]
pub struct Cli {
	#[command(subcommand)]
	pub command: Option<Command>,
}

/// What the command line asks for.
#[derive(Debug, Subcommand)]
pub enum Command {
	/// Open the terminal UI in the swarm state: swarms, convoys and the scheduler.
	///
	/// Pre-runs `/swarm`, which shows the swarm configuration. `--start`, `--pause` and
	/// `--resume` act on one convoy's scheduler as the UI opens, and `--headless` runs the
	/// JSON control facade instead of opening the UI at all.
	Swarm(Box<SwarmArgs>),
	/// Open the terminal UI in the wargame state: a game you referee.
	///
	/// Pre-runs `/wargame <scenario>`, which checks that every model calls the harness's tool
	/// before the first turn. `--list`, `--show` and `--export` read the games a run kept
	/// instead of opening the UI.
	Wargame(WargameArgs),
	/// Open the terminal UI in the build state: make the change, then verify it.
	///
	/// Pre-runs `/build [goal]`: every prompt the tab sends is answered under the build mode,
	/// which asks for the change and then the project's own checks. With a goal the first
	/// turn starts as the UI opens.
	Build(BuildArgs),
	/// Open the terminal UI in the design state: a plan, and no edit.
	///
	/// Pre-runs `/design [question]`: every prompt the tab sends is answered under the design
	/// mode, which asks for the steps, the files, the risks and the checks, and for nothing to
	/// be changed. With a question the first turn starts as the UI opens.
	Design(DesignArgs),
	/// Open the terminal UI in the kill-chain state: a tab that talks to the kill-chain analyst.
	///
	/// Pre-runs `/tabnew kill chain` and then `/kill-chain [question]`, so the analyst has a
	/// session of its own: every line typed there is its next question, and its answers stay in
	/// that tab's chat. With a question the first run starts as the UI opens.
	KillChain(KillChainArgs),
	/// Open the terminal UI in the build-chain state: a tab that talks to the build-chain analyst.
	///
	/// Pre-runs `/tabnew build chain` and then `/build-chain [question]`, so the analyst has a
	/// session of its own: every line typed there is its next question, and its answers stay in
	/// that tab's chat. With a question the first run starts as the UI opens.
	BuildChain(BuildChainArgs),
	/// Open the terminal UI with a saved conversation back in its tab.
	///
	/// Pre-runs `/resume [id]`: the conversations this workspace saved are listed as the UI
	/// opens, and with a number or `latest` that one is taken up again in the main tab.
	Resume(ResumeArgs),
	/// The headless JSON control facade for swarms, as `refinery swarm --headless`.
	///
	/// Takes one JSON object, or `-` to read one from stdin, and prints one JSON value.
	#[command(disable_help_flag = true)]
	Headless(PassThrough),
	/// The notes, the ledger and the sources in this workspace's memory file.
	#[command(disable_help_flag = true)]
	Memory(PassThrough),
	/// ProofPatch: compile a bounded change contract and gather its evidence.
	#[command(disable_help_flag = true)]
	Proofpatch(PassThrough),
	/// Time the harness's own hot paths against this workspace.
	#[command(disable_help_flag = true)]
	Bench(PassThrough),
	/// Loop Lab: run a suite, or compare two runs.
	#[command(disable_help_flag = true)]
	Lab(PassThrough),
	/// The Loop Lab agent: one request on stdin, one JSON answer on stdout.
	LabAgent,
	/// Print a shell completion script for `refinery`.
	Completions(CompletionArgs),
	/// Say what this machine is set up to answer with, and what is missing.
	///
	/// Reads the same places a session reads and prints what it found: the provider and where
	/// its key came from, every place a key is looked for, the models and the engine on this
	/// machine, and the one thing to do next. It calls no provider, so a key that is here and
	/// wrong looks the same as one that works. It exits non-zero when nothing could answer.
	/// `--fetch` brings what is missing for a session on this machine.
	Doctor(DoctorArgs),
	/// Get this machine from nothing to answering: save an API key, or fetch the model on it.
	///
	/// With no flags and a terminal it asks which. `--key` or `--key-stdin` saves a key in your
	/// configuration file, where only you can read it; `--local` fetches the chat model that
	/// answers when there is no key.
	Setup(SetupArgs),
}

/// What every state takes.
#[derive(Debug, Args)]
pub struct Common {
	/// Switch the session's model as the UI opens, as `/model <id>` does.
	#[arg(long, value_name = "MODEL")]
	pub model: Option<String>,
	/// Print the slash commands this state would pre-run, and exit without opening the UI.
	#[arg(long)]
	pub dry_run: bool,
}

/// `refinery swarm`: the swarm state, and the JSON control facade under `--headless`.
#[derive(Debug, Args)]
#[command(group(ArgGroup::new("swarm-action").multiple(false)))]
pub struct SwarmArgs {
	#[command(flatten)]
	pub common: Common,
	/// Start a convoy's scheduler as the UI opens.
	#[arg(long, value_name = "CONVOY_ID", group = "swarm-action")]
	pub start: Option<String>,
	/// Pause a convoy's scheduler.
	#[arg(long, value_name = "CONVOY_ID", group = "swarm-action")]
	pub pause: Option<String>,
	/// Resume a paused convoy's scheduler.
	#[arg(long, value_name = "CONVOY_ID", group = "swarm-action")]
	pub resume: Option<String>,
	/// The scheduler's status: for one convoy, or for all of them.
	#[arg(long, value_name = "CONVOY_ID", num_args = 0..=1, default_missing_value = "", group = "swarm-action")]
	pub scheduler: Option<String>,
	/// Set the orchestrator's mode.
	#[arg(long, value_name = "MODE", value_parser = ["mayor", "standard"], group = "swarm-action")]
	pub mode: Option<String>,
	/// Set how deep a swarm may delegate.
	#[arg(long, value_name = "DEPTH", value_parser = parse_depth, group = "swarm-action")]
	pub depth: Option<u8>,
	/// Turn the witness on or off.
	#[arg(long, value_name = "ON|OFF", value_parser = ["on", "off"], group = "swarm-action")]
	pub witness: Option<String>,
	/// Turn automatic worktrees on or off.
	#[arg(long, value_name = "ON|OFF", value_parser = ["on", "off"], group = "swarm-action")]
	pub auto_worktree: Option<String>,
	/// Turn the automatic Refinery on or off.
	#[arg(long, value_name = "ON|OFF", value_parser = ["on", "off"], group = "swarm-action")]
	pub auto_refinery: Option<String>,
	/// Offer the local model the swarm orchestration tools.
	#[arg(long, value_name = "ON|OFF", value_parser = ["on", "off"], group = "swarm-action")]
	pub local_orchestration: Option<String>,
	/// Run one convoy to completion without opening the UI, and print one JSON report.
	#[arg(
		long,
		value_name = "CONVOY_ID",
		conflicts_with = "dry_run",
		group = "swarm-action"
	)]
	pub run: Option<String>,
	/// How long `--run` waits for its convoy to go quiet, in seconds.
	#[arg(long, value_name = "SECONDS", value_parser = parse_timeout, requires = "run")]
	pub timeout: Option<u64>,
	/// Let `--run` execute one more shell command pattern, for every role. Repeatable.
	#[arg(long, value_name = "PATTERN", requires = "run")]
	pub allow_shell: Vec<String>,
	/// Run the headless JSON control facade instead of opening the UI: a JSON object, `-` for
	/// stdin, or `--help` for its own page.
	#[arg(
		long,
		value_name = "PAYLOAD",
		num_args = 0..=1,
		default_missing_value = "",
		allow_hyphen_values = true,
		conflicts_with = "dry_run",
		group = "swarm-action"
	)]
	pub headless: Option<String>,
}

/// `refinery wargame`: the wargame state, and the games a run kept under `--list|--show|--export`.
#[derive(Debug, Args)]
#[command(group(ArgGroup::new("wargame-action").multiple(false)))]
pub struct WargameArgs {
	/// Print the slash commands this state would pre-run, and exit without opening the UI.
	#[arg(long)]
	pub dry_run: bool,
	/// The scenario to play: a stem under `wargames/`, or a file in the workspace.
	#[arg(long, value_name = "SCENARIO", group = "wargame-action")]
	pub scenario: Option<String>,
	/// Play this many turns instead of the scenario's own.
	#[arg(long, value_name = "TURNS", value_parser = parse_turns, requires = "scenario")]
	pub turns: Option<u32>,
	/// Hand the table to a white cell as the game starts, as `/game auto` does.
	#[arg(long, requires = "scenario")]
	pub auto: bool,
	/// The model the whole game runs on: `local` for the server on this machine, or a model on
	/// the session's provider. Without it the game runs as the session does. It is the game's
	/// choice, not the session's: the session is left answering through what it started with.
	#[arg(long, value_name = "MODEL", requires = "scenario")]
	pub model: Option<String>,
	/// The games in this workspace's memory file, latest first.
	#[arg(long, group = "wargame-action")]
	pub list: bool,
	/// One game's log, as Markdown.
	#[arg(long, value_name = "ID|SLUG", group = "wargame-action")]
	pub show: Option<String>,
	/// With `--show`, print the game's log as JSON instead of Markdown.
	#[arg(long, requires = "show", conflicts_with_all = ["list", "export", "scenario"])]
	pub json: bool,
	/// Write one game's log to a file.
	#[arg(long, num_args = 2, value_names = ["ID|SLUG", "FILE"], group = "wargame-action")]
	pub export: Option<Vec<String>>,
}

/// `refinery build`: the build state.
#[derive(Debug, Args)]
pub struct BuildArgs {
	#[command(flatten)]
	pub common: Common,
	/// What to build. Without it the tab enters the mode and waits for a prompt.
	#[arg(value_name = "GOAL")]
	pub goal: Option<String>,
	/// Run the workspace's checks as the session opens, as `/verify` does.
	#[arg(long, conflicts_with = "clippy")]
	pub verify: bool,
	/// The same checks with clippy's lints, as `/verify clippy` does.
	#[arg(long)]
	pub clippy: bool,
}

/// `refinery design`: the design state.
#[derive(Debug, Args)]
pub struct DesignArgs {
	#[command(flatten)]
	pub common: Common,
	/// What to design. Without it the tab enters the mode and waits for a prompt.
	#[arg(value_name = "QUESTION")]
	pub question: Option<String>,
	/// Weigh the question in the background as well, as `/decide <question>` does.
	#[arg(long, requires = "question")]
	pub decide: bool,
}

/// `refinery kill-chain`: the kill-chain analyst's own session.
#[derive(Debug, Args)]
pub struct KillChainArgs {
	#[command(flatten)]
	pub common: Common,
	/// The first question to ask. Without it the tab enters the analyst's session and waits.
	#[arg(value_name = "QUESTION")]
	pub question: Option<String>,
}

impl KillChainArgs {
	/// The slash commands this state pre-runs, in order.
	pub fn pre_run(&self) -> Vec<String> {
		chain_pre_run(
			&self.common,
			"kill chain",
			"/kill-chain",
			self.question.as_deref(),
		)
	}
}

/// `refinery build-chain`: the build-chain analyst's own session.
#[derive(Debug, Args)]
pub struct BuildChainArgs {
	#[command(flatten)]
	pub common: Common,
	/// The first question to ask. Without it the tab enters the analyst's session and waits.
	#[arg(value_name = "QUESTION")]
	pub question: Option<String>,
}

impl BuildChainArgs {
	/// The slash commands this state pre-runs, in order.
	pub fn pre_run(&self) -> Vec<String> {
		chain_pre_run(
			&self.common,
			"build chain",
			"/build-chain",
			self.question.as_deref(),
		)
	}
}

/// `refinery resume`: the terminal UI with a saved conversation back in its tab.
#[derive(Debug, Args)]
pub struct ResumeArgs {
	#[command(flatten)]
	pub common: Common,
	/// The conversation to take up again: its number, as `/resume` lists them, or `latest`.
	/// Without it the conversations this workspace saved are listed as the UI opens.
	#[arg(value_name = "ID|latest")]
	pub id: Option<String>,
}

impl ResumeArgs {
	/// The slash commands this state pre-runs, in order.
	pub fn pre_run(&self) -> Vec<String> {
		let mut commands = self.common.head();
		commands.push(match &self.id {
			Some(id) => format!("/resume {id}"),
			None => "/resume".to_string(),
		});
		commands
	}
}

/// What a chain state pre-runs: a tab of the analyst's own, then the session in it. The tab is
/// named for the analyst, so the question and the answer sit together in one chat.
fn chain_pre_run(
	common: &Common,
	title: &str,
	slash: &str,
	question: Option<&str>,
) -> Vec<String> {
	let mut commands = common.head();
	commands.push(format!("/tabnew {title}"));
	commands.push(match question {
		Some(question) => format!("{slash} {question}"),
		None => slash.to_string(),
	});
	commands
}

/// Everything after a command that keeps the parser it had, passed on unchanged.
#[derive(Debug, Args)]
pub struct PassThrough {
	/// Everything after the command, passed on to it unchanged. `--help` goes with it: each of
	/// these commands answers it in its own words.
	#[arg(
		trailing_var_arg = true,
		allow_hyphen_values = true,
		value_name = "ARGS"
	)]
	pub args: Vec<String>,
}

/// `refinery setup`: save a key, or fetch the model on this machine.
#[derive(Debug, Args)]
#[command(group(ArgGroup::new("setup-action").multiple(false)))]
pub struct SetupArgs {
	/// Save this API key in your configuration file. It is in your shell history and in `ps`
	/// as well: `--key-stdin` keeps it out of both.
	#[arg(long, value_name = "KEY", group = "setup-action")]
	pub key: Option<String>,
	/// Read the API key from standard input instead of the command line.
	#[arg(long, group = "setup-action")]
	pub key_stdin: bool,
	/// The address to send the key to, for an endpoint that speaks the OpenAI API.
	#[arg(long, value_name = "URL")]
	pub base_url: Option<String>,
	/// Which API the key unlocks: openai, anthropic or compatible.
	#[arg(long, value_name = "NAME")]
	pub provider: Option<String>,
	/// Fetch the chat model this machine answers with when there is no key.
	#[arg(long, group = "setup-action")]
	pub local: bool,
	/// With `--local`, fetch the vision and drawing models as well.
	#[arg(long, requires = "local")]
	pub all: bool,
}

/// `refinery doctor`: the report, and under `--fetch` what it says is missing.
#[derive(Debug, Args)]
pub struct DoctorArgs {
	/// Fetch what a session needs to answer on this machine: the engine, and the chat model
	/// that answers.
	#[arg(long)]
	pub fetch: bool,
	/// With `--fetch`, fetch every model there is as well.
	#[arg(long, requires = "fetch")]
	pub all: bool,
}

/// `refinery completions <shell>`.
#[derive(Debug, Args)]
pub struct CompletionArgs {
	/// The shell to write a completion script for.
	#[arg(value_enum)]
	pub shell: clap_complete::Shell,
}

/// `--turns`: a whole number of turns, within what a scenario may ask for.
fn parse_turns(raw: &str) -> Result<u32, Error> {
	let turns: u32 = raw
		.trim()
		.parse()
		.explained(|_| format!("`{raw}` is not a whole number of turns"))?;
	if !(1..=MAX_TURNS as u32).contains(&turns) {
		return Err(format!("a game runs 1 to {MAX_TURNS} turns").into());
	}
	Ok(turns)
}

/// The longest a `--run` may be asked to wait: a day.
const MAX_RUN_TIMEOUT_SECS: u64 = 86_400;

/// `--timeout`: a whole number of seconds, within what a run may be asked to wait.
fn parse_timeout(raw: &str) -> Result<u64, Error> {
	let secs: u64 = raw
		.trim()
		.parse()
		.explained(|_| format!("`{raw}` is not a whole number of seconds"))?;
	if !(1..=MAX_RUN_TIMEOUT_SECS).contains(&secs) {
		return Err(format!("a run waits 1 to {MAX_RUN_TIMEOUT_SECS} seconds").into());
	}
	Ok(secs)
}

/// `--depth`: how deep a swarm may delegate, the range `/swarm depth` takes.
fn parse_depth(raw: &str) -> Result<u8, Error> {
	let depth: u8 = raw
		.trim()
		.parse()
		.explained(|_| format!("`{raw}` is not a whole number"))?;
	if !(1..=8).contains(&depth) {
		return Err("a swarm delegates 1 to 8 deep".into());
	}
	Ok(depth)
}

impl Common {
	/// What every state runs before its own command.
	fn head(&self) -> Vec<String> {
		self.model
			.as_ref()
			.map(|model| vec![format!("/model {model}")])
			.unwrap_or_default()
	}
}

impl SwarmArgs {
	/// The slash commands this state pre-runs, in order.
	pub fn pre_run(&self) -> Vec<String> {
		let mut commands = self.common.head();
		let action = if let Some(id) = &self.start {
			format!("/swarm start {id}")
		} else if let Some(id) = &self.pause {
			format!("/swarm pause {id}")
		} else if let Some(id) = &self.resume {
			format!("/swarm resume {id}")
		} else if let Some(id) = &self.scheduler {
			format!("/swarm scheduler {id}").trim_end().to_string()
		} else if let Some(mode) = &self.mode {
			format!("/swarm mode {mode}")
		} else if let Some(depth) = self.depth {
			format!("/swarm depth {depth}")
		} else if let Some(setting) = &self.witness {
			format!("/swarm witness {setting}")
		} else if let Some(setting) = &self.auto_worktree {
			format!("/swarm auto-worktree {setting}")
		} else if let Some(setting) = &self.auto_refinery {
			format!("/swarm auto-refinery {setting}")
		} else if let Some(setting) = &self.local_orchestration {
			format!("/swarm local-orchestration {setting}")
		} else {
			"/swarm".to_string()
		};
		commands.push(action);
		commands
	}
}

impl WargameArgs {
	/// The slash commands this state pre-runs, in order. The model is the game's own: it rides
	/// on `/wargame`, so the session is left answering through what it started with.
	pub fn pre_run(&self) -> Vec<String> {
		let Some(scenario) = &self.scenario else {
			// Without a scenario there is nothing to start: `/wargame` alone says what it takes.
			return vec!["/wargame".to_string()];
		};
		let mut command = format!("/wargame {scenario}");
		if let Some(turns) = self.turns {
			command.push_str(&format!(" --turns {turns}"));
		}
		if let Some(model) = &self.model {
			command.push_str(&format!(" --model {model}"));
		}
		let mut commands = vec![command];
		if self.auto {
			commands.push("/game auto".to_string());
		}
		commands
	}

	/// The arguments the games a run kept are read with, when this is not the state.
	pub fn listing(&self) -> Option<Vec<String>> {
		if self.list {
			return Some(vec!["list".to_string()]);
		}
		if let Some(game) = &self.show {
			let mut args = vec!["show".to_string(), game.clone()];
			if self.json {
				args.push("--json".to_string());
			}
			return Some(args);
		}
		self.export.as_ref().map(|export| {
			let mut args = vec!["export".to_string()];
			args.extend(export.iter().cloned());
			args
		})
	}
}

impl BuildArgs {
	/// The slash commands this state pre-runs, in order. The checks run before the goal, so
	/// the first turn starts from what they say about the workspace.
	pub fn pre_run(&self) -> Vec<String> {
		let mut commands = self.common.head();
		if self.verify {
			commands.push("/verify".to_string());
		}
		if self.clippy {
			commands.push("/verify clippy".to_string());
		}
		commands.push(match &self.goal {
			Some(goal) => format!("/build {goal}"),
			None => "/build".to_string(),
		});
		commands
	}
}

impl DesignArgs {
	/// The slash commands this state pre-runs, in order.
	pub fn pre_run(&self) -> Vec<String> {
		let mut commands = self.common.head();
		commands.push(match &self.question {
			Some(question) => format!("/design {question}"),
			None => "/design".to_string(),
		});
		if self.decide
			&& let Some(question) = &self.question
		{
			commands.push(format!("/decide {question}"));
		}
		commands
	}
}

/// Parse the command line and run what it asks for.
pub fn run() -> ExitCode {
	// A subagent's server is mounted by name, and the registry is what knows the tools.
	refinery_catalog::arm_mounting();
	match Cli::parse().command {
		None => open_tui(Vec::new()),
		Some(command) => command.run(),
	}
}

impl Command {
	fn run(self) -> ExitCode {
		match self {
			Self::Swarm(args) => {
				// A run never opens the UI, so it is answered before the state's own commands.
				if let Some(convoy_id) = &args.run {
					return crate::swarm_run::run_swarm_run_cli(
						crate::swarm_run::SwarmRunArgs {
							convoy_id: convoy_id.clone(),
							timeout_secs: args.timeout,
							allow_shell: args.allow_shell.clone(),
						},
					);
				}
				match &args.headless {
					// An empty payload is handed over as no argument at all, so the facade says what
					// it wants in its own words.
					Some(payload) if payload.is_empty() => crate::headless::run_swarm_cli(&[]),
					Some(payload) => {
						crate::headless::run_swarm_cli(std::slice::from_ref(payload))
					}
					None => open_or_print(args.common.dry_run, args.pre_run()),
				}
			}
			Self::Wargame(args) => match args.listing() {
				Some(listing) => crate::run_wargame_cli(&listing),
				None => open_or_print(args.dry_run, args.pre_run()),
			},
			Self::Build(args) => open_or_print(args.common.dry_run, args.pre_run()),
			Self::Design(args) => open_or_print(args.common.dry_run, args.pre_run()),
			Self::KillChain(args) => open_or_print(args.common.dry_run, args.pre_run()),
			Self::BuildChain(args) => open_or_print(args.common.dry_run, args.pre_run()),
			Self::Resume(args) => open_or_print(args.common.dry_run, args.pre_run()),
			Self::Headless(args) => crate::headless::run_swarm_cli(&args.args),
			Self::Memory(args) => crate::run_memory_cli(&args.args),
			Self::Proofpatch(args) => refinery_lab::proofpatch::run_proofpatch_cli(&args.args),
			Self::Bench(args) => {
				ExitCode::from(refinery_lab::bench::run_bench_cli(&args.args) as u8)
			}
			Self::Lab(args) => {
				ExitCode::from(refinery_lab::loop_lab::run_lab_cli(&args.args) as u8)
			}
			Self::LabAgent => {
				ExitCode::from(refinery_lab::loop_lab::run_lab_agent_cli() as u8)
			}
			Self::Doctor(args) => crate::doctor::run_doctor(&args),
			Self::Setup(args) => crate::setup::run_setup(&args),
			Self::Completions(args) => {
				match std::io::stdout().write_all(&completion_script(args.shell)) {
					Ok(()) => ExitCode::SUCCESS,
					// A pipe that closes early (`refinery completions bash | head`) is how the
					// script is read, not a failure.
					Err(error) if error.kind() == std::io::ErrorKind::BrokenPipe => {
						ExitCode::SUCCESS
					}
					Err(error) => {
						eprintln!("refinery completions: {error}");
						ExitCode::FAILURE
					}
				}
			}
		}
	}
}

/// The completion script for `shell`. It is built in memory, so a reader that goes away
/// cannot fail the write half way through.
fn completion_script(shell: clap_complete::Shell) -> Vec<u8> {
	let mut command = Cli::command();
	let mut script = Vec::new();
	clap_complete::generate(shell, &mut command, "refinery", &mut script);
	script
}

/// Open the terminal UI, pre-running `commands` once it is up.
fn open_tui(commands: Vec<String>) -> ExitCode {
	match AgentLoop::run_with(commands) {
		Ok(()) => ExitCode::SUCCESS,
		Err(error) => {
			eprintln!("error: {error}");
			ExitCode::FAILURE
		}
	}
}

/// `--dry-run` prints what the state would pre-run; anything else opens the UI in it.
fn open_or_print(dry_run: bool, commands: Vec<String>) -> ExitCode {
	if !dry_run {
		return open_tui(commands);
	}
	let mut text = String::new();
	for command in &commands {
		text.push_str(command);
		text.push('\n');
	}
	refinery_base::out::print(&text);
	ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
	use super::*;

	/// The command a command line parses to.
	fn parse(args: &[&str]) -> Command {
		Cli::try_parse_from(args)
			.expect("a command line that parses")
			.command
			.expect("a command")
	}

	impl Command {
		fn as_swarm(&self) -> &SwarmArgs {
			match self {
				Self::Swarm(args) => args,
				other => panic!("not the swarm state: {other:?}"),
			}
		}

		fn as_wargame(&self) -> &WargameArgs {
			match self {
				Self::Wargame(args) => args,
				other => panic!("not the wargame state: {other:?}"),
			}
		}

		fn as_build(&self) -> &BuildArgs {
			match self {
				Self::Build(args) => args,
				other => panic!("not the build state: {other:?}"),
			}
		}

		fn as_resume(&self) -> &ResumeArgs {
			match self {
				Self::Resume(args) => args,
				other => panic!("not the resume state: {other:?}"),
			}
		}

		fn as_design(&self) -> &DesignArgs {
			match self {
				Self::Design(args) => args,
				other => panic!("not the design state: {other:?}"),
			}
		}

		fn as_kill_chain(&self) -> &KillChainArgs {
			match self {
				Self::KillChain(args) => args,
				other => panic!("not the kill-chain state: {other:?}"),
			}
		}

		fn as_build_chain(&self) -> &BuildChainArgs {
			match self {
				Self::BuildChain(args) => args,
				other => panic!("not the build-chain state: {other:?}"),
			}
		}

		fn as_setup(&self) -> &SetupArgs {
			match self {
				Self::Setup(args) => args,
				other => panic!("not setup: {other:?}"),
			}
		}

		fn as_pass_through(&self) -> &PassThrough {
			match self {
				Self::Headless(args)
				| Self::Memory(args)
				| Self::Proofpatch(args)
				| Self::Bench(args)
				| Self::Lab(args) => args,
				other => panic!("not a command that keeps its parser: {other:?}"),
			}
		}
	}

	#[test]
	fn no_command_opens_the_ui_with_nothing_pre_run() {
		assert!(Cli::try_parse_from(["refinery"]).unwrap().command.is_none());
	}

	#[test]
	fn every_state_pre_runs_its_own_command() {
		assert_eq!(
			parse(&["refinery", "swarm"]).as_swarm().pre_run(),
			["/swarm"]
		);
		assert_eq!(
			parse(&["refinery", "wargame"]).as_wargame().pre_run(),
			["/wargame"]
		);
		assert_eq!(
			parse(&["refinery", "build"]).as_build().pre_run(),
			["/build"]
		);
		assert_eq!(
			parse(&["refinery", "design"]).as_design().pre_run(),
			["/design"]
		);
		assert_eq!(
			parse(&["refinery", "resume"]).as_resume().pre_run(),
			["/resume"]
		);
	}

	#[test]
	fn the_resume_state_takes_up_the_conversation_it_is_given() {
		assert_eq!(
			parse(&["refinery", "resume", "latest"])
				.as_resume()
				.pre_run(),
			["/resume latest"]
		);
		assert_eq!(
			parse(&["refinery", "resume", "12"]).as_resume().pre_run(),
			["/resume 12"]
		);
	}

	#[test]
	fn each_chain_state_opens_a_tab_of_its_own_and_puts_the_analyst_in_it() {
		assert_eq!(
			parse(&["refinery", "kill-chain"]).as_kill_chain().pre_run(),
			["/tabnew kill chain", "/kill-chain"]
		);
		assert_eq!(
			parse(&["refinery", "build-chain", "where did the line freeze?"])
				.as_build_chain()
				.pre_run(),
			[
				"/tabnew build chain",
				"/build-chain where did the line freeze?"
			]
		);
		// The model is switched before the analyst's tab is opened, so the run answers on it.
		assert_eq!(
			parse(&[
				"refinery",
				"kill-chain",
				"--model",
				"kimi",
				"how long does find take?"
			])
			.as_kill_chain()
			.pre_run(),
			[
				"/model kimi",
				"/tabnew kill chain",
				"/kill-chain how long does find take?"
			]
		);
	}

	#[test]
	fn a_model_is_switched_before_the_state_runs() {
		assert_eq!(
			parse(&["refinery", "build", "--model", "kimi", "add clap"])
				.as_build()
				.pre_run(),
			["/model kimi", "/build add clap"]
		);
	}

	#[test]
	fn the_swarm_flags_are_the_swarm_commands() {
		for (args, expected) in [
			(
				vec!["refinery", "swarm", "--start", "convoy-1"],
				"/swarm start convoy-1",
			),
			(
				vec!["refinery", "swarm", "--pause", "convoy-1"],
				"/swarm pause convoy-1",
			),
			(
				vec!["refinery", "swarm", "--resume", "convoy-1"],
				"/swarm resume convoy-1",
			),
			(vec!["refinery", "swarm", "--scheduler"], "/swarm scheduler"),
			(
				vec!["refinery", "swarm", "--scheduler", "convoy-1"],
				"/swarm scheduler convoy-1",
			),
			(
				vec!["refinery", "swarm", "--mode", "mayor"],
				"/swarm mode mayor",
			),
			(vec!["refinery", "swarm", "--depth", "3"], "/swarm depth 3"),
			(
				vec!["refinery", "swarm", "--witness", "on"],
				"/swarm witness on",
			),
			(
				vec!["refinery", "swarm", "--auto-worktree", "off"],
				"/swarm auto-worktree off",
			),
			(
				vec!["refinery", "swarm", "--auto-refinery", "on"],
				"/swarm auto-refinery on",
			),
		] {
			assert_eq!(parse(&args).as_swarm().pre_run(), [expected], "{args:?}");
		}
	}

	#[test]
	fn two_swarm_actions_at_once_and_a_bad_value_are_refused() {
		assert!(
			Cli::try_parse_from(["refinery", "swarm", "--start", "a", "--pause", "b"])
				.is_err()
		);
		assert!(Cli::try_parse_from(["refinery", "swarm", "--mode", "boss"]).is_err());
		assert!(Cli::try_parse_from(["refinery", "swarm", "--depth", "9"]).is_err());
		assert!(Cli::try_parse_from(["refinery", "swarm", "--witness", "maybe"]).is_err());
	}

	#[test]
	fn a_game_takes_its_scenario_its_turns_its_model_and_a_white_cell() {
		assert_eq!(
			parse(&[
				"refinery",
				"wargame",
				"--scenario",
				"strait",
				"--turns",
				"3",
				"--auto"
			])
			.as_wargame()
			.pre_run(),
			["/wargame strait --turns 3", "/game auto"]
		);
		// The model is the game's own choice: it rides on the command, and the session is left
		// answering through what it started with.
		assert_eq!(
			parse(&[
				"refinery",
				"wargame",
				"--scenario",
				"strait",
				"--model",
				"local"
			])
			.as_wargame()
			.pre_run(),
			["/wargame strait --model local"]
		);
		// The turns a scenario may ask for are the turns a flag may ask for.
		assert!(
			Cli::try_parse_from([
				"refinery",
				"wargame",
				"--scenario",
				"strait",
				"--turns",
				"0"
			])
			.is_err()
		);
		assert!(
			Cli::try_parse_from([
				"refinery",
				"wargame",
				"--scenario",
				"strait",
				"--turns",
				"31"
			])
			.is_err()
		);
		// Turns, a model and a white cell mean nothing without a game to play.
		assert!(Cli::try_parse_from(["refinery", "wargame", "--turns", "3"]).is_err());
		assert!(Cli::try_parse_from(["refinery", "wargame", "--model", "local"]).is_err());
		assert!(Cli::try_parse_from(["refinery", "wargame", "--auto"]).is_err());
	}

	#[test]
	fn the_games_a_run_kept_are_read_without_the_ui() {
		assert_eq!(
			parse(&["refinery", "wargame", "--list"])
				.as_wargame()
				.listing(),
			Some(vec!["list".to_string()])
		);
		assert_eq!(
			parse(&["refinery", "wargame", "--show", "strait"])
				.as_wargame()
				.listing(),
			Some(vec!["show".to_string(), "strait".to_string()])
		);
		assert_eq!(
			parse(&["refinery", "wargame", "--export", "3", "wargames/three.md"])
				.as_wargame()
				.listing(),
			Some(vec![
				"export".to_string(),
				"3".to_string(),
				"wargames/three.md".to_string()
			])
		);
		// A scenario and a listing are two different things.
		assert!(
			Cli::try_parse_from(["refinery", "wargame", "--scenario", "strait", "--list"])
				.is_err()
		);
		assert_eq!(
			parse(&["refinery", "wargame", "--scenario", "strait"])
				.as_wargame()
				.listing(),
			None
		);
	}

	#[test]
	fn a_game_is_shown_as_json_when_it_is_asked_for() {
		assert_eq!(
			parse(&["refinery", "wargame", "--show", "strait", "--json"])
				.as_wargame()
				.listing(),
			Some(vec![
				"show".to_string(),
				"strait".to_string(),
				"--json".to_string()
			])
		);
		// JSON is a way of showing a game: it means nothing without one, and nothing beside
		// another way of reading the file or playing a game either.
		assert!(Cli::try_parse_from(["refinery", "wargame", "--json"]).is_err());
		assert!(Cli::try_parse_from(["refinery", "wargame", "--list", "--json"]).is_err());
		assert!(
			Cli::try_parse_from(["refinery", "wargame", "--export", "3", "f.md", "--json"])
				.is_err()
		);
		assert!(
			Cli::try_parse_from(["refinery", "wargame", "--scenario", "strait", "--json"])
				.is_err()
		);
	}

	#[test]
	fn the_build_state_checks_the_workspace_before_it_builds() {
		assert_eq!(
			parse(&["refinery", "build", "--clippy", "add clap"])
				.as_build()
				.pre_run(),
			["/verify clippy", "/build add clap"]
		);
		assert_eq!(
			parse(&["refinery", "build", "--verify"])
				.as_build()
				.pre_run(),
			["/verify", "/build"]
		);
		assert!(Cli::try_parse_from(["refinery", "build", "--verify", "--clippy"]).is_err());
	}

	#[test]
	fn the_design_state_can_weigh_its_question_too() {
		assert_eq!(
			parse(&["refinery", "design", "build or buy?", "--decide"])
				.as_design()
				.pre_run(),
			["/design build or buy?", "/decide build or buy?"]
		);
		// Nothing to weigh without a question.
		assert!(Cli::try_parse_from(["refinery", "design", "--decide"]).is_err());
	}

	#[test]
	fn the_facade_keeps_its_payload_under_a_flag_and_under_its_own_command() {
		let payload = r#"{"action": "list"}"#;
		assert_eq!(
			parse(&["refinery", "swarm", "--headless", payload])
				.as_swarm()
				.headless
				.as_deref(),
			Some(payload)
		);
		// The facade's own help reaches it, rather than clap's.
		assert_eq!(
			parse(&["refinery", "swarm", "--headless", "--help"])
				.as_swarm()
				.headless
				.as_deref(),
			Some("--help")
		);
		assert_eq!(
			parse(&["refinery", "headless", "-"]).as_pass_through().args,
			["-"]
		);
		// Everything after `--headless` is the payload, so a flag there is the facade's to
		// refuse, in its own words.
		assert_eq!(
			parse(&["refinery", "swarm", "--headless", "--dry-run"])
				.as_swarm()
				.headless
				.as_deref(),
			Some("--dry-run")
		);
		// A state that runs something else is not also a dry run.
		assert!(
			Cli::try_parse_from(["refinery", "swarm", "--dry-run", "--headless"]).is_err()
		);
	}

	#[test]
	fn the_commands_that_keep_their_parser_keep_their_arguments() {
		assert_eq!(
			parse(&["refinery", "memory", "search", "rehearsal"])
				.as_pass_through()
				.args,
			["search", "rehearsal"]
		);
		assert_eq!(
			parse(&["refinery", "bench", "--json"])
				.as_pass_through()
				.args,
			["--json"]
		);
		assert_eq!(
			parse(&["refinery", "lab", "compare", "a.json", "b.json"])
				.as_pass_through()
				.args,
			["compare", "a.json", "b.json"]
		);
		assert_eq!(
			parse(&["refinery", "proofpatch", "--help"])
				.as_pass_through()
				.args,
			["--help"]
		);
	}

	#[test]
	fn a_completion_script_names_the_binary_and_every_state() {
		let script = String::from_utf8(completion_script(clap_complete::Shell::Bash))
			.expect("a script of text");
		assert!(script.contains("refinery"));
		for state in [
			"swarm",
			"wargame",
			"build",
			"design",
			"kill-chain",
			"build-chain",
		] {
			assert!(script.contains(state), "{state} is not completed");
		}
	}

	#[test]
	fn setup_saves_a_key_or_fetches_a_model_and_never_both() {
		let with_key = parse(&["refinery", "setup", "--key", "sk-x"]);
		let save = with_key.as_setup();
		assert_eq!(save.key.as_deref(), Some("sk-x"));
		assert!(!save.local && !save.all);

		let from_stdin = parse(&["refinery", "setup", "--key-stdin"]);
		let piped = from_stdin.as_setup();
		assert!(piped.key_stdin && piped.key.is_none());

		let fetching = parse(&["refinery", "setup", "--local", "--all"]);
		let local = fetching.as_setup();
		assert!(local.local && local.all);

		// Two things at once is not a thing.
		assert!(
			Cli::try_parse_from(["refinery", "setup", "--key", "sk-x", "--local"]).is_err()
		);
		assert!(
			Cli::try_parse_from(["refinery", "setup", "--key", "sk-x", "--key-stdin"])
				.is_err()
		);
		assert!(Cli::try_parse_from(["refinery", "setup", "--local", "--key-stdin"]).is_err());
		// `--all` is nothing without `--local`.
		assert!(Cli::try_parse_from(["refinery", "setup", "--all"]).is_err());
	}

	#[test]
	fn the_key_s_flags_go_with_a_key() {
		let command = parse(&[
			"refinery",
			"setup",
			"--key",
			"sk-x",
			"--base-url",
			"https://openrouter.ai/api/v1",
			"--provider",
			"compatible",
		]);
		let beside = command.as_setup();
		assert_eq!(
			beside.base_url.as_deref(),
			Some("https://openrouter.ai/api/v1")
		);
		assert_eq!(beside.provider.as_deref(), Some("compatible"));
	}

	#[test]
	fn doctor_reports_by_default_and_fetches_under_a_flag() {
		let plain = parse(&["refinery", "doctor"]);
		let Command::Doctor(args) = &plain else {
			panic!("not doctor: {plain:?}");
		};
		assert!(!args.fetch && !args.all);

		let fetching = parse(&["refinery", "doctor", "--fetch"]);
		let Command::Doctor(args) = &fetching else {
			panic!("not doctor: {fetching:?}");
		};
		assert!(args.fetch && !args.all);

		let everything = parse(&["refinery", "doctor", "--fetch", "--all"]);
		let Command::Doctor(args) = &everything else {
			panic!("not doctor: {everything:?}");
		};
		assert!(args.fetch && args.all);

		// Nothing else is taken, and `--all` means nothing without `--fetch`.
		assert!(Cli::try_parse_from(["refinery", "doctor", "--verbose"]).is_err());
		assert!(Cli::try_parse_from(["refinery", "doctor", "--all"]).is_err());
	}

	#[test]
	fn an_unknown_command_is_refused_with_what_clap_says() {
		let error = Cli::try_parse_from(["refinery", "frobnicate"]).unwrap_err();
		assert_eq!(error.kind(), clap::error::ErrorKind::InvalidSubcommand);
	}

	#[test]
	fn every_command_answers_help_and_names_what_it_does() {
		let mut command = Cli::command();
		let named: Vec<String> = command
			.get_subcommands()
			.map(|sub| sub.get_name().to_string())
			.collect();
		for expected in [
			"swarm",
			"wargame",
			"build",
			"design",
			"kill-chain",
			"build-chain",
			"headless",
			"memory",
			"proofpatch",
			"bench",
			"lab",
			"lab-agent",
			"completions",
			"doctor",
			"setup",
		] {
			assert!(
				named.iter().any(|name| name == expected),
				"{expected} is not a command: {named:?}"
			);
		}
		for sub in command.get_subcommands_mut() {
			assert!(
				sub.get_about().is_some(),
				"{} has no help text",
				sub.get_name()
			);
			let help = sub.render_long_help().to_string();
			assert!(
				!help.trim().is_empty(),
				"{} renders no help",
				sub.get_name()
			);
		}
		// Every state is named on the front page.
		let front = command.render_long_help().to_string();
		for state in [
			"swarm",
			"wargame",
			"build",
			"design",
			"kill-chain",
			"build-chain",
		] {
			assert!(front.contains(state), "{state} is not on the front page");
		}
	}

	#[test]
	fn a_run_takes_its_convoy_its_timeout_and_its_grants() {
		let command = parse(&[
			"refinery",
			"swarm",
			"--run",
			"convoy-1",
			"--timeout",
			"600",
			"--allow-shell",
			"cargo test*",
			"--allow-shell",
			"git status",
		]);
		let swarm = command.as_swarm();
		assert_eq!(swarm.run.as_deref(), Some("convoy-1"));
		assert_eq!(swarm.timeout, Some(600));
		assert_eq!(swarm.allow_shell, ["cargo test*", "git status"]);
	}

	#[test]
	fn a_run_is_one_action_and_its_own_flags_need_it() {
		// A run and another swarm action are two different things to do.
		assert!(
			Cli::try_parse_from(["refinery", "swarm", "--run", "a", "--start", "b"]).is_err()
		);
		assert!(
			Cli::try_parse_from(["refinery", "swarm", "--run", "a", "--headless", "{}"])
				.is_err()
		);
		// A run never opens the UI, so it is never also a dry run.
		assert!(
			Cli::try_parse_from(["refinery", "swarm", "--run", "a", "--dry-run"]).is_err()
		);
		// Its flags mean nothing without a convoy to run.
		assert!(Cli::try_parse_from(["refinery", "swarm", "--timeout", "600"]).is_err());
		assert!(
			Cli::try_parse_from(["refinery", "swarm", "--allow-shell", "cargo test"]).is_err()
		);
		// And the wait is a whole number of seconds a run may actually be given.
		assert!(
			Cli::try_parse_from(["refinery", "swarm", "--run", "a", "--timeout", "0"])
				.is_err()
		);
		assert!(
			Cli::try_parse_from(["refinery", "swarm", "--run", "a", "--timeout", "86401"])
				.is_err()
		);
		assert!(
			Cli::try_parse_from(["refinery", "swarm", "--run", "a", "--timeout", "soon"])
				.is_err()
		);
	}
}
