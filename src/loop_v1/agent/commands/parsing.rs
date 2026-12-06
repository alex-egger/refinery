//! Slash-command outcome and parsing types.

use crate::loop_v1::model::ModelSpec;

pub(in crate::loop_v1::agent) enum SlashOutcome {
	Continue,
	Quit,
	SwitchModel(ModelSpec),
	DiscoverMcp(String),
	OffMcp(String),
	Steer(String),
	QueueEdit,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::loop_v1::agent) enum ParsedCommand<'a> {
	Quit,
	Help,
	Verbosity(&'a str),
	Model(&'a str),
	Tools,
	Skills,
	Memory(&'a str),
	Usage,
	Sources(&'a str),
	Ach(&'a str),
	Watch(&'a str),
	Dossier(&'a str),
	Redteam(&'a str),
	Decide(&'a str),
	Audit(&'a str),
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
	Steer(&'a str),
	Tasks(&'a str),
	Queue(&'a str),
	Swarm(&'a str, &'a str),
	Unknown(&'a str),
}

pub(in crate::loop_v1::agent) fn parse_slash_command(raw: &str) -> ParsedCommand<'_> {
	let mut parts = raw.trim().splitn(2, char::is_whitespace);
	let cmd = parts.next().unwrap_or("");
	let arg = parts.next().map(str::trim).unwrap_or("");

	match cmd {
		"/q" | "/quit" | "/exit" => ParsedCommand::Quit,
		"/h" | "/help" | "/?" => ParsedCommand::Help,
		"/m" | "/model" => ParsedCommand::Model(arg),
		"/v" | "/verbosity" => ParsedCommand::Verbosity(arg),
		"/tools" => ParsedCommand::Tools,
		"/skills" => ParsedCommand::Skills,
		"/memory" => ParsedCommand::Memory(arg),
		"/usage" => ParsedCommand::Usage,
		"/sources" => ParsedCommand::Sources(arg),
		"/ach" => ParsedCommand::Ach(arg),
		"/watch" => ParsedCommand::Watch(arg),
		"/dossier" => ParsedCommand::Dossier(arg),
		"/redteam" => ParsedCommand::Redteam(arg),
		"/decide" => ParsedCommand::Decide(arg),
		"/audit" => ParsedCommand::Audit(arg),
		"/status" => ParsedCommand::Status,
		"/mcp" => ParsedCommand::Mcp(arg),
		"/s" | "/p" => ParsedCommand::History(arg),
		"/c" | "/compact" => ParsedCommand::Compact(arg),
		"/prune" => ParsedCommand::Prune(arg),
		"/context" | "/tokens" => ParsedCommand::Context,
		"/b" | "/budget" | "/limits" => ParsedCommand::Budget(arg),
		"/permissions" | "/perms" => ParsedCommand::Permissions(arg),
		"/paste" => ParsedCommand::Paste(arg),
		"/clear" | "/reset" => ParsedCommand::Clear,
		"/undo" => ParsedCommand::Undo(arg),
		"/checkpoint" => ParsedCommand::Checkpoint(arg),
		"/diff" => ParsedCommand::Diff(arg),
		"/verify" => ParsedCommand::Verify(arg),
		"/steer" => ParsedCommand::Steer(arg),
		"/tasks" => ParsedCommand::Tasks(arg),
		"/queue" | "/que" => ParsedCommand::Queue(arg),
		"/proofpatch" => ParsedCommand::Swarm("proofpatch", arg),
		"/swarm" => ParsedCommand::Swarm("swarm", arg),
		"/convoy" => ParsedCommand::Swarm("convoy", arg),
		"/refinery" => ParsedCommand::Swarm("refinery", arg),
		"/escalations" => ParsedCommand::Swarm("escalations", arg),
		"/worktrees" => ParsedCommand::Swarm("worktrees", arg),
		_ => ParsedCommand::Unknown(cmd),
	}
}
