//! One table of every command the composer accepts.
//!
//! The names a session answers to used to live in four places: the parser's `match`, the
//! hand-written `/help` rows, the palette's fixed twelve entries, and nowhere at all for `/`
//! completion. They drifted apart, so `/prune`, `/undo`, `/checkpoint`, `/diff`, `/verify`,
//! `/steer`, `/queue`, `/budget`, `/ops` and `/palette` all worked while the help text and
//! the palette did not name them.
//!
//! This module is the one list. `/help`, the palette, the suggestion for a typo, and the list
//! that opens over the input box while a `/` is typed are all read from it, and a test walks
//! every entry to prove the parser and the workbench still answer it.

/// What a command does, for the dispatcher. The agent answers most; the workbench answers the
/// ones that change tab state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandId {
	Quit,
	Help,
	Verbosity,
	Model,
	Models,
	Setup,
	Tools,
	Skills,
	Memory,
	Resume,
	Usage,
	Sources,
	Ach,
	Watch,
	Dossier,
	Redteam,
	Decide,
	Audit,
	KillChain,
	BuildChain,
	Wargame,
	Game,
	Status,
	Mcp,
	History,
	Compact,
	Prune,
	Context,
	Budget,
	Permissions,
	Paste,
	Clear,
	Undo,
	Checkpoint,
	Diff,
	Verify,
	Build,
	Design,
	Steer,
	Tasks,
	Queue,
	Proofpatch,
	Swarm,
	Convoy,
	Refinery,
	Escalations,
	Worktrees,
	Palette,
	Ops,
	TabNew,
	TabNext,
	TabPrev,
	TabFirst,
	TabLast,
	TabClose,
	Tabs,
	TabSelect,
	TabRename,
	TabPick,
	TabJump,
	Tab,
}

/// One command: the name to type, what else answers to it, what it takes, and what it does.
#[derive(Debug, Clone, Copy)]
pub struct CommandSpec {
	pub name: &'static str,
	/// The other slash spellings that reach the same command.
	pub aliases: &'static [&'static str],
	/// What the ex line (`:v`, `:model`) accepts for it.
	pub ex: &'static [&'static str],
	/// The shape of what follows it, as help and the palette show it.
	pub args: &'static str,
	pub summary: &'static str,
	pub id: CommandId,
}

impl CommandSpec {
	/// Whether the agent's dispatcher answers it. The workbench answers the rest, and the parser
	/// leaves them `Unknown` so a headless run says what it would say today.
	pub fn answered_by_host(&self) -> bool {
		!matches!(
			self.id,
			CommandId::Palette
				| CommandId::Ops
				| CommandId::TabNew
				| CommandId::TabNext
				| CommandId::TabPrev
				| CommandId::TabFirst
				| CommandId::TabLast
				| CommandId::TabClose
				| CommandId::Tabs
				| CommandId::TabSelect
				| CommandId::TabRename
				| CommandId::TabPick
				| CommandId::TabJump
				| CommandId::Tab
		)
	}

	/// The name with its argument shape, as one line.
	pub fn label(&self) -> String {
		if self.args.is_empty() {
			self.name.to_string()
		} else {
			format!("{} {}", self.name, self.args)
		}
	}

	/// Every slash spelling of it, the name first.
	pub fn spellings(&self) -> impl Iterator<Item = &'static str> {
		std::iter::once(self.name).chain(self.aliases.iter().copied())
	}
}

/// Every command, in the order help and the palette show them.
pub const COMMANDS: &[CommandSpec] = &[
	CommandSpec {
		name: "/help",
		aliases: &["/h", "/?"],
		ex: &["h", "help", "?"],
		args: "",
		summary: "every command, and the keys that apply",
		id: CommandId::Help,
	},
	CommandSpec {
		name: "/model",
		aliases: &["/m"],
		ex: &["m", "model"],
		args: "[<id>]",
		summary: "the models this key can reach, or switch live",
		id: CommandId::Model,
	},
	CommandSpec {
		name: "/models",
		aliases: &[],
		ex: &[],
		args: "[search <words>|install <id or org/name[@file]>|use <id>|remove <id>]",
		summary: "the models this machine can run: which are here, a search of Hugging Face, and putting one on or taking one off",
		id: CommandId::Models,
	},
	CommandSpec {
		name: "/setup",
		aliases: &[],
		ex: &[],
		args: "[key]",
		summary: "how this session is set up: the provider, where its key came from, the models here; `key` saves an API key",
		id: CommandId::Setup,
	},
	CommandSpec {
		name: "/v",
		aliases: &["/verbosity"],
		ex: &["v", "verbosity"],
		args: "[verbose|full|compact]",
		summary: "cycle or set reasoning and tool output verbosity",
		id: CommandId::Verbosity,
	},
	CommandSpec {
		name: "/tools",
		aliases: &[],
		ex: &["tools", "ls"],
		args: "",
		summary: "connected MCP servers, and every registered tool",
		id: CommandId::Tools,
	},
	CommandSpec {
		name: "/skills",
		aliases: &[],
		ex: &[],
		args: "",
		summary: "the skills installed, by source, and which are loaded",
		id: CommandId::Skills,
	},
	CommandSpec {
		name: "/memory",
		aliases: &[],
		ex: &[],
		args: "[forget <id>]",
		summary: "the notes kept for later sessions; forget one",
		id: CommandId::Memory,
	},
	CommandSpec {
		name: "/resume",
		aliases: &[],
		ex: &[],
		args: "[<id> | latest | forget <id>]",
		summary: "the conversations saved for this workspace; take one up again",
		id: CommandId::Resume,
	},
	CommandSpec {
		name: "/usage",
		aliases: &[],
		ex: &[],
		args: "",
		summary: "what this run's model calls took, and what was refused",
		id: CommandId::Usage,
	},
	CommandSpec {
		name: "/sources",
		aliases: &[],
		ex: &[],
		args: "[check <file>]",
		summary: "what the tools fetched and kept; check a report's citations",
		id: CommandId::Sources,
	},
	CommandSpec {
		name: "/ach",
		aliases: &[],
		ex: &[],
		args: "[rate m e h score]",
		summary: "the competing-hypotheses matrix, its totals, and your override of a rating",
		id: CommandId::Ach,
	},
	CommandSpec {
		name: "/watch",
		aliases: &[],
		ex: &[],
		args: "[run [name]]",
		summary: "the watches and when each is next due; run one, or everything due",
		id: CommandId::Watch,
	},
	CommandSpec {
		name: "/dossier",
		aliases: &[],
		ex: &[],
		args: "[export|remove]",
		summary: "the entities a source states and their links; export them; remove one",
		id: CommandId::Dossier,
	},
	CommandSpec {
		name: "/redteam",
		aliases: &[],
		ex: &[],
		args: "<file|text>",
		summary: "four stances argue against your document; the ranked report lands when done",
		id: CommandId::Redteam,
	},
	CommandSpec {
		name: "/decide",
		aliases: &[],
		ex: &[],
		args: "<question>",
		summary: "a decision weighed in the background; the ranking lands in decisions/",
		id: CommandId::Decide,
	},
	CommandSpec {
		name: "/audit",
		aliases: &[],
		ex: &[],
		args: "[layer…]",
		summary: "the host audit, as a background job on the blue_team specialist",
		id: CommandId::Audit,
	},
	CommandSpec {
		name: "/kill-chain",
		aliases: &["/killchain"],
		ex: &[],
		args: "[<question>|off]",
		summary: "this tab talks to the kill-chain analyst; its answers stay in this chat",
		id: CommandId::KillChain,
	},
	CommandSpec {
		name: "/build-chain",
		aliases: &["/buildchain"],
		ex: &[],
		args: "[<question>|off]",
		summary: "this tab talks to the build-chain analyst; its answers stay in this chat",
		id: CommandId::BuildChain,
	},
	CommandSpec {
		name: "/wargame",
		aliases: &[],
		ex: &[],
		args: "<scenario>",
		summary: "start a game in this tab, with you as its referee",
		id: CommandId::Wargame,
	},
	CommandSpec {
		name: "/game",
		aliases: &[],
		ex: &[],
		args: "[auto|end|log|export]",
		summary: "the game in this tab: hand rulings to a white cell, end it, its log",
		id: CommandId::Game,
	},
	CommandSpec {
		name: "/status",
		aliases: &[],
		ex: &[],
		args: "",
		summary: "build against current Git and source fingerprints; restart need",
		id: CommandId::Status,
	},
	CommandSpec {
		name: "/mcp",
		aliases: &[],
		ex: &["mcp"],
		args: "[status|on|discover|off [server|*]]",
		summary: "MCP servers, and turning them on or off at a safe boundary",
		id: CommandId::Mcp,
	},
	CommandSpec {
		name: "/s",
		aliases: &["/p"],
		ex: &["s", "p", "messages", "history"],
		args: "[raw]",
		summary: "the conversation history; raw for the whole dump",
		id: CommandId::History,
	},
	CommandSpec {
		name: "/c",
		aliases: &["/compact"],
		ex: &["c", "compact"],
		args: "[aggressive|ultra|<Nk>|set ...]",
		summary: "compact now, switch profile, or tune a token target",
		id: CommandId::Compact,
	},
	CommandSpec {
		name: "/prune",
		aliases: &[],
		ex: &["prune"],
		args: "[0..N|aggressive|ultra|all]",
		summary: "prune stale and superseded tool output from the context",
		id: CommandId::Prune,
	},
	CommandSpec {
		name: "/context",
		aliases: &["/tokens"],
		ex: &[],
		args: "",
		summary: "context tokens, prompt and schema cost, the largest contributors",
		id: CommandId::Context,
	},
	CommandSpec {
		name: "/budget",
		aliases: &["/b", "/limits"],
		ex: &["budget"],
		args: "[turns|cost|...]",
		summary: "turn, token and spend budgets, and setting them",
		id: CommandId::Budget,
	},
	CommandSpec {
		name: "/permissions",
		aliases: &["/perms"],
		ex: &[],
		args: "[allow|ask|block <tool|class>]",
		summary: "which tools ask before they run; answer up front",
		id: CommandId::Permissions,
	},
	CommandSpec {
		name: "/paste",
		aliases: &[],
		ex: &[],
		args: "[drop]",
		summary: "an image from the clipboard goes with the next prompt; drop puts it back",
		id: CommandId::Paste,
	},
	CommandSpec {
		name: "/clear",
		aliases: &["/reset"],
		ex: &["clear", "reset", "new"],
		args: "",
		summary: "clear the conversation history",
		id: CommandId::Clear,
	},
	CommandSpec {
		name: "/undo",
		aliases: &[],
		ex: &["undo"],
		args: "[name]",
		summary: "roll the workspace back to the pre-turn or a named checkpoint",
		id: CommandId::Undo,
	},
	CommandSpec {
		name: "/checkpoint",
		aliases: &[],
		ex: &[],
		args: "[save|list|restore <name>|diff <name>]",
		summary: "snapshot the workspace, or list the checkpoints",
		id: CommandId::Checkpoint,
	},
	CommandSpec {
		name: "/diff",
		aliases: &[],
		ex: &["diff"],
		args: "[stat|<name>]",
		summary: "the workspace diff, or a checkpoint's changes",
		id: CommandId::Diff,
	},
	CommandSpec {
		name: "/verify",
		aliases: &[],
		ex: &["verify"],
		args: "[clippy|test]",
		summary: "format, check and test the workspace",
		id: CommandId::Verify,
	},
	CommandSpec {
		name: "/build",
		aliases: &[],
		ex: &["build"],
		args: "[<goal>|off]",
		summary: "this tab builds: make the change, then verify it",
		id: CommandId::Build,
	},
	CommandSpec {
		name: "/design",
		aliases: &[],
		ex: &["design"],
		args: "[<question>|off]",
		summary: "this tab designs: a plan, and no edit",
		id: CommandId::Design,
	},
	CommandSpec {
		name: "/steer",
		aliases: &[],
		ex: &["steer"],
		args: "<directive>",
		summary: "steer the running orchestrator or its subagents",
		id: CommandId::Steer,
	},
	CommandSpec {
		name: "/tasks",
		aliases: &[],
		ex: &["tasks"],
		args: "[cancel <id|all>|steer <id> <msg>|result <id>|show <id>|running|queued]",
		summary: "the delegated subagents, and cancelling one",
		id: CommandId::Tasks,
	},
	CommandSpec {
		name: "/queue",
		aliases: &["/que"],
		ex: &["queue"],
		args: "[drop [idx]|clear|edit]",
		summary: "the prompts queued behind the running turn",
		id: CommandId::Queue,
	},
	CommandSpec {
		name: "/swarm",
		aliases: &[],
		ex: &[],
		args: "[scheduler|pause|resume|start <id>]",
		summary: "swarms, and the process-local Convoy supervisors",
		id: CommandId::Swarm,
	},
	CommandSpec {
		name: "/convoy",
		aliases: &[],
		ex: &[],
		args: "[list|show|create|dispatch <id>]",
		summary: "convoys: create, inspect and dispatch",
		id: CommandId::Convoy,
	},
	CommandSpec {
		name: "/refinery",
		aliases: &[],
		ex: &[],
		args: "[run <id>]",
		summary: "the Refinery: verified merges",
		id: CommandId::Refinery,
	},
	CommandSpec {
		name: "/escalations",
		aliases: &[],
		ex: &[],
		args: "",
		summary: "the blockers waiting for an answer",
		id: CommandId::Escalations,
	},
	CommandSpec {
		name: "/worktrees",
		aliases: &[],
		ex: &[],
		args: "[prune]",
		summary: "the managed Git worktrees",
		id: CommandId::Worktrees,
	},
	CommandSpec {
		name: "/proofpatch",
		aliases: &[],
		ex: &[],
		args: "run <spec>",
		summary: "execute a bounded contract; approve it with /refinery",
		id: CommandId::Proofpatch,
	},
	CommandSpec {
		name: "/tab",
		aliases: &[],
		ex: &[],
		args: "new|next|prev|first|last|close|list|rename|switch|pick|jump [arg]",
		summary: "the tab commands, by subcommand",
		id: CommandId::Tab,
	},
	CommandSpec {
		name: "/tabnew",
		aliases: &[],
		ex: &["tabnew", "tabe", "tabedit"],
		args: "[title]",
		summary: "a new independent session tab",
		id: CommandId::TabNew,
	},
	CommandSpec {
		name: "/tabnext",
		aliases: &[],
		ex: &["tabnext", "tabn"],
		args: "[n]",
		summary: "the next tab, or the nth from the start",
		id: CommandId::TabNext,
	},
	CommandSpec {
		name: "/tabprev",
		aliases: &[],
		ex: &["tabprev", "tabp", "tabprevious", "tabN", "tabNext"],
		args: "[n]",
		summary: "the previous tab, or n tabs back",
		id: CommandId::TabPrev,
	},
	CommandSpec {
		name: "/tabfirst",
		aliases: &[],
		ex: &["tabfirst", "tabfir", "tabrewind", "tabr"],
		args: "",
		summary: "the first tab",
		id: CommandId::TabFirst,
	},
	CommandSpec {
		name: "/tablast",
		aliases: &[],
		ex: &["tablast", "tabl"],
		args: "",
		summary: "the last tab",
		id: CommandId::TabLast,
	},
	CommandSpec {
		name: "/tabclose",
		aliases: &[],
		ex: &["tabclose", "tabc"],
		args: "[id]",
		summary: "close an idle tab; refuses one that still owns work",
		id: CommandId::TabClose,
	},
	CommandSpec {
		name: "/tabs",
		aliases: &[],
		ex: &["tabs"],
		args: "",
		summary: "the tabs, with running, queued, draft and unread state",
		id: CommandId::Tabs,
	},
	CommandSpec {
		name: "/tabselect",
		aliases: &[],
		ex: &[],
		args: "<id>",
		summary: "switch to a tab by its session id",
		id: CommandId::TabSelect,
	},
	CommandSpec {
		name: "/tabrename",
		aliases: &[],
		ex: &[],
		args: "<title>",
		summary: "rename the active tab",
		id: CommandId::TabRename,
	},
	CommandSpec {
		name: "/tabpick",
		aliases: &[],
		ex: &[],
		args: "",
		summary: "the tabs live: what each holds and spends, and the one waiting for you (F4)",
		id: CommandId::TabPick,
	},
	CommandSpec {
		name: "/tabjump",
		aliases: &[],
		ex: &[],
		args: "",
		summary: "the tab whose call has waited longest (F5)",
		id: CommandId::TabJump,
	},
	CommandSpec {
		name: "/palette",
		aliases: &[],
		ex: &["palette"],
		args: "",
		summary: "the command palette (F2)",
		id: CommandId::Palette,
	},
	CommandSpec {
		name: "/ops",
		aliases: &[],
		ex: &["ops"],
		args: "",
		summary: "the shared-checkout operations drawer (F3)",
		id: CommandId::Ops,
	},
	CommandSpec {
		name: "/q",
		aliases: &["/quit", "/exit"],
		ex: &["q", "q!", "qa", "qa!", "quit", "exit"],
		args: "",
		summary: "exit the harness and print the session's token and cost summary",
		id: CommandId::Quit,
	},
];

/// The command a slash spelling reaches, if any.
pub fn lookup(name: &str) -> Option<&'static CommandSpec> {
	COMMANDS
		.iter()
		.find(|spec| spec.spellings().any(|spelling| spelling == name))
}

/// The command an ex-line verb reaches, if any.
pub(crate) fn lookup_ex(verb: &str) -> Option<&'static CommandSpec> {
	COMMANDS.iter().find(|spec| spec.ex.contains(&verb))
}

/// How well `spec` answers `query`: 0 is no match, and a lower score is a better one.
fn score(spec: &CommandSpec, query: &str) -> Option<u8> {
	let query = query.trim_start_matches('/').to_ascii_lowercase();
	if query.is_empty() {
		return Some(3);
	}
	let name = spec.name.trim_start_matches('/').to_ascii_lowercase();
	if name == query {
		return Some(0);
	}
	if name.starts_with(&query) {
		return Some(1);
	}
	if spec.spellings().any(|spelling| {
		spelling
			.trim_start_matches('/')
			.to_ascii_lowercase()
			.starts_with(&query)
	}) {
		return Some(2);
	}
	if name.contains(&query)
		|| spec
			.aliases
			.iter()
			.any(|alias| alias.to_ascii_lowercase().contains(&query))
	{
		return Some(3);
	}
	if spec.summary.to_ascii_lowercase().contains(&query) {
		return Some(4);
	}
	None
}

/// Every command that answers `query`, best first, then in table order.
pub(crate) fn search(query: &str) -> Vec<&'static CommandSpec> {
	let mut found: Vec<(u8, usize, &'static CommandSpec)> = COMMANDS
		.iter()
		.enumerate()
		.filter_map(|(idx, spec)| score(spec, query).map(|rank| (rank, idx, spec)))
		.collect();
	found.sort_by_key(|(rank, idx, _)| (*rank, *idx));
	found.into_iter().map(|(_, _, spec)| spec).collect()
}

/// The commands a mistyped name was probably meant to be: what `search` finds, and anything
/// within two edits of a spelling.
pub fn suggest(name: &str) -> Vec<&'static CommandSpec> {
	let mut found = search(name);
	let needle = name.trim_start_matches('/').to_ascii_lowercase();
	for spec in COMMANDS {
		if found.iter().any(|known| known.name == spec.name) {
			continue;
		}
		let close = spec.spellings().any(|spelling| {
			let spelling = spelling.trim_start_matches('/').to_ascii_lowercase();
			spelling.len() + needle.len() > 2 && distance(&spelling, &needle) <= 2
		});
		if close {
			found.push(spec);
		}
	}
	found
}

/// The Levenshtein distance between two words, for `suggest`.
fn distance(a: &str, b: &str) -> usize {
	let b: Vec<char> = b.chars().collect();
	let mut row: Vec<usize> = (0..=b.len()).collect();
	for (i, ca) in a.chars().enumerate() {
		let mut diagonal = row[0];
		row[0] = i + 1;
		for (j, cb) in b.iter().enumerate() {
			let cost = usize::from(ca != *cb);
			let next = (row[j] + 1).min(row[j + 1] + 1).min(diagonal + cost);
			diagonal = row[j + 1];
			row[j + 1] = next;
		}
	}
	row[b.len()]
}

#[cfg(test)]
mod tests;
