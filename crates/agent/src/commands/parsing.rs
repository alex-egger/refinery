//! Slash-command outcome and parsing types.
//!
//! The names come from [`refinery_tui::command_table`], so a command that is not in the table
//! is not a command: help, the palette, the suggestion for a typo and the completion list are all
//! read from the same list the parser matches against.

use crate::mode::Mode;
use refinery_base::ModelSpec;
use refinery_tui::{
	SecretPrompt,
	command_table::{self, CommandId},
};

pub(crate) enum SlashOutcome {
	Continue,
	Quit,
	SwitchModel(ModelSpec),
	DiscoverMcp(String),
	OffMcp(String),
	AllowMcp(String),
	Steer(String),
	QueueEdit,
	/// The prompt that takes an API key, which the loop shows until it is answered.
	AskKey(SecretPrompt),
	/// The mode this tab answers in from now on, and the first prompt to answer in it.
	Mode(Option<Mode>, Option<String>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ParsedCommand<'a> {
	Quit,
	Help,
	Verbosity(&'a str),
	Model(&'a str),
	Models(&'a str),
	Setup(&'a str),
	Tools,
	Skills,
	Memory(&'a str),
	Resume(&'a str),
	Usage,
	Sources(&'a str),
	Ach(&'a str),
	Watch(&'a str),
	Dossier(&'a str),
	Redteam(&'a str),
	Decide(&'a str),
	Audit(&'a str),
	KillChain(&'a str),
	BuildChain(&'a str),
	Wargame(&'a str),
	Game(&'a str),
	Status,
	Mcp(&'a str),
	History(&'a str),
	Compact(&'a str),
	Prune(&'a str),
	Context,
	Budget(&'a str),
	Permissions(&'a str),
	Paste(&'a str),
	Clear,
	Undo(&'a str),
	Checkpoint(&'a str),
	Diff(&'a str),
	Verify(&'a str),
	Build(&'a str),
	Design(&'a str),
	Steer(&'a str),
	Tasks(&'a str),
	Queue(&'a str),
	Swarm(&'a str, &'a str),
	Unknown(&'a str),
}

/// What a table entry stands for, with what followed it on the line. `None` for the entries the
/// workbench answers before the dispatcher sees them.
fn parsed(id: CommandId, arg: &str) -> Option<ParsedCommand<'_>> {
	Some(match id {
		CommandId::Quit => ParsedCommand::Quit,
		CommandId::Help => ParsedCommand::Help,
		CommandId::Verbosity => ParsedCommand::Verbosity(arg),
		CommandId::Model => ParsedCommand::Model(arg),
		CommandId::Models => ParsedCommand::Models(arg),
		CommandId::Setup => ParsedCommand::Setup(arg),
		CommandId::Tools => ParsedCommand::Tools,
		CommandId::Skills => ParsedCommand::Skills,
		CommandId::Memory => ParsedCommand::Memory(arg),
		CommandId::Resume => ParsedCommand::Resume(arg),
		CommandId::Usage => ParsedCommand::Usage,
		CommandId::Sources => ParsedCommand::Sources(arg),
		CommandId::Ach => ParsedCommand::Ach(arg),
		CommandId::Watch => ParsedCommand::Watch(arg),
		CommandId::Dossier => ParsedCommand::Dossier(arg),
		CommandId::Redteam => ParsedCommand::Redteam(arg),
		CommandId::Decide => ParsedCommand::Decide(arg),
		CommandId::Audit => ParsedCommand::Audit(arg),
		CommandId::KillChain => ParsedCommand::KillChain(arg),
		CommandId::BuildChain => ParsedCommand::BuildChain(arg),
		CommandId::Wargame => ParsedCommand::Wargame(arg),
		CommandId::Game => ParsedCommand::Game(arg),
		CommandId::Status => ParsedCommand::Status,
		CommandId::Mcp => ParsedCommand::Mcp(arg),
		CommandId::History => ParsedCommand::History(arg),
		CommandId::Compact => ParsedCommand::Compact(arg),
		CommandId::Prune => ParsedCommand::Prune(arg),
		CommandId::Context => ParsedCommand::Context,
		CommandId::Budget => ParsedCommand::Budget(arg),
		CommandId::Permissions => ParsedCommand::Permissions(arg),
		CommandId::Paste => ParsedCommand::Paste(arg),
		CommandId::Clear => ParsedCommand::Clear,
		CommandId::Undo => ParsedCommand::Undo(arg),
		CommandId::Checkpoint => ParsedCommand::Checkpoint(arg),
		CommandId::Diff => ParsedCommand::Diff(arg),
		CommandId::Verify => ParsedCommand::Verify(arg),
		CommandId::Build => ParsedCommand::Build(arg),
		CommandId::Design => ParsedCommand::Design(arg),
		CommandId::Steer => ParsedCommand::Steer(arg),
		CommandId::Tasks => ParsedCommand::Tasks(arg),
		CommandId::Queue => ParsedCommand::Queue(arg),
		CommandId::Proofpatch => ParsedCommand::Swarm("proofpatch", arg),
		CommandId::Swarm => ParsedCommand::Swarm("swarm", arg),
		CommandId::Convoy => ParsedCommand::Swarm("convoy", arg),
		CommandId::Refinery => ParsedCommand::Swarm("refinery", arg),
		CommandId::Escalations => ParsedCommand::Swarm("escalations", arg),
		CommandId::Worktrees => ParsedCommand::Swarm("worktrees", arg),
		_ => return None,
	})
}

pub(crate) fn parse_slash_command(raw: &str) -> ParsedCommand<'_> {
	let mut parts = raw.trim().splitn(2, char::is_whitespace);
	let cmd = parts.next().unwrap_or("");
	let arg = parts.next().map(str::trim).unwrap_or("");
	match command_table::lookup(cmd).and_then(|spec| parsed(spec.id, arg)) {
		Some(parsed) => parsed,
		None => ParsedCommand::Unknown(cmd),
	}
}
