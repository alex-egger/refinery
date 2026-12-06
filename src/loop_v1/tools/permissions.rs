//! What each tool does to a workspace, and what the user has said about it this run.
//!
//! Every tool the root model can call has a class: it reads, it changes files, it runs commands
//! or other agents, or it reaches the network. [`PermissionHook`] asks the user before any of
//! them runs, unless they have already answered for that tool. An answer holds for the run; it is
//! never written to disk.

use std::{
	collections::BTreeMap,
	sync::{LazyLock, RwLock},
	time::Duration,
};

use rig::{
	ErrorKind, ErrorReport,
	agent::{AgentHook, DispatchAction, DispatchEvent, HookContext, StepEventKind},
	effect::EffectKind,
};
use serde_json::Value;

use crate::loop_v1::{
	memory::ToolMarks,
	tools::workspace::{current_interactive_session, current_task_context},
};

use super::approval::{ApprovalDecision, approve_tool_requests, request_tool_approval};

/// The one tool with a prompt of its own. It is arbitrary, so it asks every time.
pub(crate) const SHELL: &str = "shell";

/// How long a call waits for the user's answer. A person has to read it; past this it is refused.
const APPROVAL_WAIT: Duration = Duration::from_secs(600);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum PermissionClass {
	Read,
	Write,
	Run,
	Network,
}

const CLASSES: [PermissionClass; 4] = [
	PermissionClass::Read,
	PermissionClass::Write,
	PermissionClass::Run,
	PermissionClass::Network,
];

impl PermissionClass {
	pub(crate) fn label(self) -> &'static str {
		match self {
			Self::Read => "read",
			Self::Write => "write",
			Self::Run => "run",
			Self::Network => "network",
		}
	}

	/// The class as `/permissions` names it: one of the four, or all of them.
	pub(crate) fn group(word: &str) -> Option<Group> {
		match word.trim().to_ascii_lowercase().as_str() {
			"read" | "reads" => Some(Group::Class(Self::Read)),
			"write" | "writes" | "edit" | "edits" => Some(Group::Class(Self::Write)),
			"run" | "runs" => Some(Group::Class(Self::Run)),
			"network" => Some(Group::Class(Self::Network)),
			"all" | "*" => Some(Group::All),
			_ => None,
		}
	}
}

/// What a `/permissions` answer is about: one class, a tool by name, or everything.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Group {
	Class(PermissionClass),
	Tool(String),
	All,
}

/// What a call does, in the order the prompt names it.
const CLASS_TABLE: &[(&str, PermissionClass)] = &[
	("read_directory", PermissionClass::Read),
	("read_file", PermissionClass::Read),
	("file_outline", PermissionClass::Read),
	("code_context", PermissionClass::Read),
	("grep", PermissionClass::Read),
	("inspect_crate", PermissionClass::Read),
	("find_symbol", PermissionClass::Read),
	("ast_query", PermissionClass::Read),
	("workspace_diff", PermissionClass::Read),
	("pdf_read", PermissionClass::Read),
	("csv_profile", PermissionClass::Read),
	("spc_chart", PermissionClass::Read),
	("image_read", PermissionClass::Read),
	("skill", PermissionClass::Read),
	("recall", PermissionClass::Read),
	("remember", PermissionClass::Write),
	("ach", PermissionClass::Write),
	("dossier_add", PermissionClass::Write),
	("dossier_link", PermissionClass::Write),
	("dossier_query", PermissionClass::Read),
	("library_add", PermissionClass::Write),
	("source_search", PermissionClass::Read),
	("source_open", PermissionClass::Read),
	("library_search", PermissionClass::Read),
	("xlsx_read", PermissionClass::Read),
	("create_directory", PermissionClass::Write),
	("write_file", PermissionClass::Write),
	("append_file", PermissionClass::Write),
	("patch_lines", PermissionClass::Write),
	("move_file", PermissionClass::Write),
	("delete_file", PermissionClass::Write),
	("refactor_rename", PermissionClass::Write),
	("checkpoint_workspace", PermissionClass::Write),
	("pdf_write", PermissionClass::Write),
	("image_gen", PermissionClass::Write),
	("cargo_fmt", PermissionClass::Write),
	("commit_host_patch", PermissionClass::Write),
	("shell", PermissionClass::Run),
	("cargo_check", PermissionClass::Run),
	("cargo_test", PermissionClass::Run),
	("cargo_verify", PermissionClass::Run),
	("delegate_task", PermissionClass::Run),
	("swarm_orchestrate", PermissionClass::Run),
	("escalate_blocker", PermissionClass::Run),
	("web_fetch", PermissionClass::Network),
	("docs_search", PermissionClass::Network),
	("dns_lookup", PermissionClass::Network),
	("tls_cert", PermissionClass::Network),
	("http_headers", PermissionClass::Network),
	("web_search", PermissionClass::Network),
	("wayback_fetch", PermissionClass::Network),
	("wayback_lookup", PermissionClass::Network),
	("feed_read", PermissionClass::Network),
	("watch", PermissionClass::Network),
	("rdap_lookup", PermissionClass::Network),
	("cert_history", PermissionClass::Network),
	("host_profile", PermissionClass::Network),
	("ioc_check", PermissionClass::Network),
	("sanctions_check", PermissionClass::Network),
	("contract_lookup", PermissionClass::Network),
	("congress_search", PermissionClass::Network),
	("govinfo_search", PermissionClass::Network),
	("crs_search", PermissionClass::Network),
	("attack_lookup", PermissionClass::Network),
	("advisory_lookup", PermissionClass::Network),
	("case_lookup", PermissionClass::Network),
	("country_profile", PermissionClass::Network),
	("datasheet_lookup", PermissionClass::Network),
	("edgar_filing", PermissionClass::Network),
	("flight_track", PermissionClass::Network),
	("ship_track", PermissionClass::Network),
	("sam_lookup", PermissionClass::Network),
	("ioc_extract", PermissionClass::Read),
	("email_headers", PermissionClass::Read),
];

/// The class of a tool of ours. A tool from an MCP server has none here.
pub(crate) fn class_of(tool: &str) -> Option<PermissionClass> {
	CLASS_TABLE
		.iter()
		.find(|(name, _)| *name == tool)
		.map(|(_, class)| *class)
}

/// How the prompt finishes "`tool` wants to …". A tool without a line here is described by its
/// class.
const VERBS: &[(&str, &str)] = &[
	("read_directory", "list"),
	("read_file", "read"),
	("file_outline", "outline"),
	("code_context", "read around"),
	("grep", "search for"),
	("inspect_crate", "read a dependency"),
	("find_symbol", "look up"),
	("ast_query", "query"),
	("workspace_diff", "diff the workspace"),
	("pdf_read", "read"),
	("csv_profile", "profile"),
	("spc_chart", "chart"),
	("image_read", "look at"),
	("skill", "load"),
	("recall", "look up earlier notes with"),
	("remember", "keep a note"),
	("dossier_add", "keep an entity in the dossier with"),
	("dossier_link", "link two entities in the dossier with"),
	("dossier_query", "read the neighbourhood of"),
	(
		"library_add",
		"add a file of the workspace to the library with",
	),
	("source_search", "search the stored sources with"),
	("source_open", "read a stored source with"),
	("library_search", "search the library with"),
	("xlsx_read", "read a range of a spreadsheet with"),
	("create_directory", "create a directory"),
	("write_file", "write"),
	("append_file", "append to"),
	("patch_lines", "edit"),
	("move_file", "move"),
	("delete_file", "delete"),
	("refactor_rename", "rename across files"),
	("checkpoint_workspace", "snapshot the workspace"),
	("pdf_write", "write"),
	("image_gen", "draw"),
	("cargo_fmt", "reformat the workspace with"),
	("commit_host_patch", "commit the workspace"),
	("cargo_check", "build with"),
	("cargo_test", "run tests with"),
	("cargo_verify", "verify the workspace with"),
	("delegate_task", "start a subagent"),
	("swarm_orchestrate", "start a swarm"),
	("web_fetch", "fetch"),
	("docs_search", "search the web for"),
	("dns_lookup", "look up DNS records for"),
	("tls_cert", "read the certificate of"),
	("http_headers", "ask for the headers of"),
	("web_search", "search the web with"),
	("wayback_fetch", "fetch an archived page with"),
	("wayback_lookup", "list the captures of"),
	("feed_read", "read a feed with"),
	("watch", "run the watches with"),
	("rdap_lookup", "look up the registry record of"),
	("cert_history", "read the certificates logged for"),
	("host_profile", "read what is published about"),
	("ioc_extract", "read the indicators in"),
	("ioc_check", "check"),
	("email_headers", "read the headers of"),
	("sanctions_check", "screen"),
	("contract_lookup", "search the federal awards of"),
	("congress_search", "search the bills of"),
	("govinfo_search", "search the published documents of"),
	("crs_search", "search the reports of"),
	("attack_lookup", "look up a technique in"),
	("advisory_lookup", "read a vulnerability in"),
	("case_lookup", "search the cases of"),
	("country_profile", "read the indicators of"),
	("datasheet_lookup", "find the datasheet of"),
	("edgar_filing", "read the filings of"),
	("flight_track", "track the aircraft over"),
	("ship_track", "track the vessels in"),
	("sam_lookup", "search SAM.gov for"),
	("ach", "score the competing hypotheses in"),
];

pub(crate) fn verb(tool: &str, class: PermissionClass) -> &'static str {
	VERBS
		.iter()
		.find(|(name, _)| *name == tool)
		.map(|(_, verb)| *verb)
		.unwrap_or_else(|| match class {
			PermissionClass::Read => "read",
			PermissionClass::Write => "change something",
			PermissionClass::Run => "run",
			PermissionClass::Network => "reach the network",
		})
}

/// What happens when the root model calls a tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Rule {
	/// Ask the user, every time.
	Ask,
	/// The user has allowed it for the rest of the run.
	Allow,
	/// The user has blocked it for the rest of the run.
	Block,
}

impl Rule {
	/// The answer as a sentence ends with it: "allowed", "blocked".
	pub(crate) fn name(self) -> &'static str {
		match self {
			Self::Ask => "asks",
			Self::Allow => "allowed",
			Self::Block => "blocked",
		}
	}

	pub(crate) fn label(self) -> &'static str {
		match self {
			Self::Ask => "ask",
			Self::Allow => "allow",
			Self::Block => "block",
		}
	}
}

#[derive(Default)]
struct Rules {
	/// Answers for one tool.
	tools: BTreeMap<String, Rule>,
	/// Answers for a whole class, which a tool of ours and an MCP tool share.
	classes: BTreeMap<PermissionClass, Rule>,
}

static RULES: LazyLock<RwLock<Rules>> = LazyLock::new(|| RwLock::new(Rules::default()));

fn rules() -> std::sync::RwLockWriteGuard<'static, Rules> {
	RULES.write().unwrap_or_else(|error| error.into_inner())
}

/// What happens to a call of `tool`, given its class.
pub(crate) fn rule_for(tool: &str, class: PermissionClass) -> Rule {
	if tool == SHELL {
		return Rule::Ask;
	}
	let rules = RULES.read().unwrap_or_else(|error| error.into_inner());
	rules
		.tools
		.get(tool)
		.or_else(|| rules.classes.get(&class))
		.copied()
		.unwrap_or(Rule::Ask)
}

/// What the user answered for a whole class, when they did.
pub(crate) fn class_rule(class: PermissionClass) -> Rule {
	RULES
		.read()
		.unwrap_or_else(|error| error.into_inner())
		.classes
		.get(&class)
		.copied()
		.unwrap_or(Rule::Ask)
}

/// The user answered for `group`.
pub(crate) fn answer(group: &Group, rule: Rule) {
	let mut rules = rules();
	match group {
		Group::Tool(name) => {
			rules.tools.insert(name.clone(), rule);
		}
		Group::Class(class) => {
			rules.classes.insert(*class, rule);
		}
		Group::All => {
			for class in CLASSES {
				rules.classes.insert(class, rule);
			}
			rules.tools.clear();
		}
	}
}

/// Take an answer back, so `group` asks again.
pub(crate) fn forget(group: &Group) {
	let mut rules = rules();
	match group {
		Group::Tool(name) => {
			rules.tools.remove(name);
		}
		Group::Class(class) => {
			rules.classes.remove(class);
		}
		Group::All => {
			rules.tools.clear();
			rules.classes.clear();
		}
	}
}

/// Every answer that is not the default, by name: tools first, then classes.
pub(crate) fn answered() -> Vec<(String, Rule)> {
	let rules = RULES.read().unwrap_or_else(|error| error.into_inner());
	rules
		.tools
		.iter()
		.map(|(name, rule)| (name.clone(), *rule))
		.chain(
			rules
				.classes
				.iter()
				.map(|(class, rule)| (class.label().to_string(), *rule)),
		)
		.collect()
}

/// One line on what a call is about, made of its arguments: the path, pattern, URL or query it
/// names. A long value shows its first line, cut short. An empty line means no arguments.
pub(crate) fn summary(args: &str) -> String {
	let Ok(Value::Object(map)) = serde_json::from_str::<Value>(args) else {
		return one_line(args, LIMIT);
	};
	// JSON lists a call's arguments by name; what the call is on goes first.
	let mut keys: Vec<&String> = map.keys().collect();
	keys.sort_by_key(|key| {
		LEADS
			.iter()
			.position(|lead| *lead == key.as_str())
			.unwrap_or(usize::MAX)
	});
	let parts: Vec<String> = keys
		.into_iter()
		.filter_map(|key| short(key, &map[key]))
		.collect();
	if parts.is_empty() {
		return String::new();
	}
	one_line(&parts.join(" · "), LIMIT)
}

/// The arguments that say what a call is on, the most telling first.
const LEADS: &[&str] = &[
	"prompt", "path", "file", "files", "command", "url", "query", "pattern", "task", "tasks",
	"name", "text",
];

/// How much of a call's arguments the prompt shows.
const LIMIT: usize = 200;
/// How much of any one argument.
const ARG_LIMIT: usize = 72;
/// A list longer than this is summarized as its length.
const LIST_LIMIT: usize = 4;
/// How much of any one record in a list.
const ITEM_LIMIT: usize = 44;

/// `key value` for an argument a person can read at a glance.
fn short(key: &str, value: &Value) -> Option<String> {
	let text = match value {
		Value::String(text) => one_line(text, ARG_LIMIT),
		Value::Number(_) | Value::Bool(_) => value.to_string(),
		Value::Array(items) if items.iter().all(|item| item.is_string()) => {
			if items.len() > LIST_LIMIT {
				format!("{} items", items.len())
			} else {
				items
					.iter()
					.filter_map(Value::as_str)
					.map(|item| one_line(item, ARG_LIMIT))
					.collect::<Vec<_>>()
					.join(", ")
			}
		}
		// A list of records shows what each one is: the prompt of a task, the path of a file.
		Value::Array(items) if items.iter().all(Value::is_object) => {
			if items.len() > LIST_LIMIT {
				format!("{} items", items.len())
			} else {
				let shown: Vec<String> = items.iter().filter_map(lead_of).collect();
				if shown.is_empty() {
					return None;
				}
				format!(
					"{}: {}",
					items.len(),
					shown
						.iter()
						.map(|lead| format!("\"{lead}\""))
						.collect::<Vec<_>>()
						.join(" · ")
				)
			}
		}
		_ => return None,
	};
	Some(format!("{key} {text}"))
}

/// The one line of a task, file or other record that says what it is: its prompt, task or
/// description, else the first of [`LEADS`] it has, else its first text.
fn lead_of(item: &Value) -> Option<String> {
	let Value::Object(map) = item else {
		return None;
	};
	let text = |value: &Value| value.as_str().map(|text| one_line(text, ITEM_LIMIT));
	["prompt", "task", "description"]
		.into_iter()
		.find_map(|key| map.get(key).and_then(text))
		.or_else(|| {
			map.keys()
				.find(|key| LEADS.contains(&key.as_str()))
				.and_then(|key| text(&map[key]))
		})
		.or_else(|| map.values().find_map(text))
}

/// The first line of `text`, with its runs of spaces folded, cut to `max` characters. Control
/// characters never appear.
fn one_line(text: &str, max: usize) -> String {
	let line = text
		.lines()
		.map(str::trim)
		.find(|line| !line.is_empty())
		.unwrap_or("");
	let mut flat = String::new();
	let mut kept = 0;
	let mut chars = line.chars();
	for ch in chars.by_ref() {
		if ch.is_control() || (ch == ' ' && flat.ends_with(' ')) {
			continue;
		}
		if kept == max {
			if chars.any(|rest| !rest.is_whitespace() && !rest.is_control()) {
				flat.pop();
				flat.push('…');
			}
			break;
		}
		flat.push(ch);
		kept += 1;
	}
	flat
}

/// Asks the user before a root session's tool call runs.
///
/// It rides on the root agent only. A `shell` command asks inside the tool and is left alone
/// here, so nothing is asked twice. A worker's calls run under the launch the user approved, and
/// a run with no one to ask goes as it did before.
#[derive(Clone)]
pub(crate) struct PermissionHook {
	server: rig::tool::server::ToolServerHandle,
}

impl PermissionHook {
	pub(crate) fn new(server: rig::tool::server::ToolServerHandle) -> Self {
		Self { server }
	}

	/// The class of a call. An MCP tool that says it is read-only is a read; any other tool of
	/// unknown effect is held to the stricter answer and treated as a write.
	fn class(&self, tool: &str) -> PermissionClass {
		if let Some(class) = class_of(tool) {
			return class;
		}
		let declared = self
			.server
			.snapshot()
			.definitions()
			.iter()
			.find(|definition| definition.name.as_str() == tool)
			.is_some_and(|definition| definition.annotations.read_only());
		if declared {
			PermissionClass::Read
		} else {
			PermissionClass::Write
		}
	}

	/// Put the call to the user and wait for the answer. `asked` is set once the question is on
	/// screen, which the ledger wants to know.
	async fn ask(
		&self,
		session: u64,
		name: &str,
		args: &str,
		asked: &mut bool,
	) -> DispatchAction {
		let class = self.class(name);
		// An image says what draws it and what that costs, which its arguments alone do not.
		let about =
			crate::loop_v1::image::approval(name, args).unwrap_or_else(|| summary(args));
		let wait = match request_tool_approval(session, name, class, about) {
			Ok(wait) => {
				*asked = true;
				wait
			}
			Err(reason) => return refuse(name, reason, false),
		};
		let resolution = match tokio::time::timeout(APPROVAL_WAIT, wait.wait()).await {
			Ok(Ok(resolution)) => resolution,
			Ok(Err(error)) => return refuse(name, error, false),
			Err(_) => {
				return refuse(
					name,
					"ten minutes passed without an answer".to_string(),
					false,
				);
			}
		};
		match resolution.decision {
			ApprovalDecision::Approved => DispatchAction::proceed(),
			ApprovalDecision::ApprovedAlways => {
				answer(&Group::Tool(name.to_string()), Rule::Allow);
				approve_tool_requests(name);
				DispatchAction::proceed()
			}
			ApprovalDecision::Denied => refuse(
				name,
				resolution
					.reason
					.unwrap_or_else(|| "the user refused it".to_string()),
				true,
			),
		}
	}

	/// What happens to the call: it goes through, or it is refused.
	async fn gate(&self, name: &str, args: &str, asked: &mut bool) -> DispatchAction {
		// A shell command asks inside the tool, with the command on screen.
		if name == SHELL {
			return DispatchAction::proceed();
		}
		// A worker runs under the launch the user approved when it was delegated.
		if current_task_context().is_some() {
			return DispatchAction::proceed();
		}
		// No interactive session: nobody to ask, so the call goes as it did before.
		let Some(session) = current_interactive_session() else {
			return DispatchAction::proceed();
		};
		match rule_for(name, self.class(name)) {
			Rule::Allow => DispatchAction::proceed(),
			Rule::Block => refuse(
				name,
				"it is blocked for this run (/permissions)".into(),
				false,
			),
			Rule::Ask => self.ask(session, name, args, asked).await,
		}
	}
}

impl AgentHook for PermissionHook {
	fn name(&self) -> Option<String> {
		Some("tool_permissions".to_string())
	}

	fn observes(&self, kind: StepEventKind) -> bool {
		matches!(kind, StepEventKind::ToolDispatch)
	}

	async fn on_dispatch(
		&self,
		ctx: &HookContext,
		event: DispatchEvent<'_>,
	) -> DispatchAction {
		let EffectKind::ToolCall { name, args } = event.kind else {
			return DispatchAction::proceed();
		};
		let mut asked = false;
		let action = self.gate(name, args, &mut asked).await;
		// For the ledger: the class of the call, whether the user was asked, and whether it was
		// refused. A refused call gets no outcome, so this is the last that is seen of it.
		ToolMarks::permitted(
			ctx.scratchpad(),
			event.id,
			name,
			self.class(name).label(),
			asked,
			matches!(action, DispatchAction::Deny(_)),
		);
		action
	}
}

/// The call does not run, and the model is told why. A refusal by the user adds that the tool
/// should not be tried again on the model's own.
fn refuse(tool: &str, reason: String, by_user: bool) -> DispatchAction {
	let mut message = format!("{tool} did not run: {reason}.");
	if by_user {
		message.push_str(" Do not call it again unless the user asks for it.");
	}
	DispatchAction::deny(
		ErrorReport::new(ErrorKind::Denied, message)
			.refused()
			.with_retryable(false),
	)
}

#[cfg(test)]
mod tests {
	use super::*;

	/// The answers are one table for the whole process, so the tests that change it take turns.
	static TAKE_TURNS: std::sync::Mutex<()> = std::sync::Mutex::new(());

	fn turn() -> std::sync::MutexGuard<'static, ()> {
		TAKE_TURNS.lock().unwrap_or_else(|error| error.into_inner())
	}

	#[test]
	fn every_tool_of_ours_has_a_class() {
		let mut unclassified = Vec::new();
		for name in crate::loop_v1::tools::ROOT_NATIVE_TOOL_NAMES
			.iter()
			.copied()
		{
			if class_of(name).is_none() {
				unclassified.push(name);
			}
		}
		assert!(unclassified.is_empty(), "{unclassified:?}");
		assert_eq!(class_of(SHELL), Some(PermissionClass::Run));
		assert_eq!(class_of("some_mcp_tool"), None);
	}

	#[test]
	fn every_class_has_a_group_name() {
		for class in CLASSES {
			assert_eq!(
				PermissionClass::group(class.label()),
				Some(Group::Class(class))
			);
			assert_eq!(
				PermissionClass::group(&format!(" {} ", class.label().to_uppercase())),
				Some(Group::Class(class))
			);
		}
		assert_eq!(PermissionClass::group("all"), Some(Group::All));
		assert_eq!(PermissionClass::group("nonsense"), None);
	}

	#[test]
	fn an_answer_for_one_tool_wins_over_its_class() {
		let _turn = turn();
		answer(&Group::Class(PermissionClass::Read), Rule::Allow);
		assert_eq!(
			rule_for("grep", PermissionClass::Read),
			Rule::Allow,
			"a class answer covers its tools"
		);
		assert_eq!(rule_for("write_file", PermissionClass::Write), Rule::Ask);
		answer(&Group::Tool("read_file".into()), Rule::Block);
		assert_eq!(
			rule_for("read_file", PermissionClass::Read),
			Rule::Block,
			"a tool answer wins over its class"
		);
		forget(&Group::Tool("read_file".into()));
		assert_eq!(
			rule_for("read_file", PermissionClass::Read),
			Rule::Allow,
			"back to the class answer"
		);
		forget(&Group::Class(PermissionClass::Read));
		assert_eq!(rule_for("read_file", PermissionClass::Read), Rule::Ask);
	}

	#[test]
	fn an_answer_for_everything_leaves_the_shell_alone() {
		let _turn = turn();
		answer(&Group::All, Rule::Allow);
		for name in crate::loop_v1::tools::ROOT_NATIVE_TOOL_NAMES
			.iter()
			.copied()
		{
			let class = class_of(name).unwrap();
			if name == SHELL {
				assert_eq!(rule_for(name, class), Rule::Ask, "the shell always asks");
			} else {
				assert_eq!(rule_for(name, class), Rule::Allow, "{name}");
			}
		}
		assert_eq!(
			rule_for("an_mcp_tool", PermissionClass::Write),
			Rule::Allow,
			"an unknown tool shares the write answer"
		);
		forget(&Group::All);
		assert_eq!(rule_for("write_file", PermissionClass::Write), Rule::Ask);
	}

	#[test]
	fn answers_are_listed_tools_first() {
		let _turn = turn();
		assert!(answered().is_empty());
		answer(&Group::Tool("delete_file".into()), Rule::Block);
		answer(&Group::Class(PermissionClass::Read), Rule::Allow);
		assert_eq!(
			answered(),
			vec![
				("delete_file".to_string(), Rule::Block),
				("read".to_string(), Rule::Allow)
			]
		);
		forget(&Group::All);
		assert!(answered().is_empty());
	}

	#[test]
	fn a_summary_names_what_the_call_is_about() {
		assert_eq!(
			summary(r#"{"file":"src/main.rs","start_line":40,"end_line":120}"#),
			"file src/main.rs · end_line 120 · start_line 40"
		);
		assert_eq!(
			summary(r#"{"pattern":"TODO","path":"src"}"#),
			"path src · pattern TODO"
		);
		assert_eq!(
			summary(r#"{"url":"https://example.com/a","max_chars":4000}"#),
			"url https://example.com/a · max_chars 4000"
		);
		// A file's content is one argument like any other: its first line, cut short.
		let write = serde_json::json!({"path": "notes/a.md", "content": "# Title\n\nbody"});
		assert_eq!(
			summary(&write.to_string()),
			"path notes/a.md · content # Title"
		);
		assert_eq!(summary("{}"), "");
		assert_eq!(summary("not json"), "not json");
	}

	#[test]
	fn a_long_value_is_cut_and_a_long_list_is_counted() {
		let long = "x".repeat(200);
		assert_eq!(
			summary(&format!(r#"{{"path":"{long}"}}"#)),
			format!("path {}…", "x".repeat(71))
		);
		assert_eq!(
			summary(r#"{"files":["a.rs","b.rs","c.rs","d.rs","e.rs"]}"#),
			"files 5 items"
		);
		assert_eq!(summary(r#"{"files":["a.rs","b.rs"]}"#), "files a.rs, b.rs");
		// A record with no text in it is left out rather than dumped.
		assert_eq!(
			summary(r#"{"file":"a.rs","ranges":[{"from":1,"to":2}]}"#),
			"file a.rs"
		);
		assert_eq!(summary(r#"{"flag":true,"n":3}"#), "flag true · n 3");
	}

	#[test]
	fn a_delegation_shows_what_would_be_delegated() {
		let tasks = serde_json::json!({
			"summary_only": true,
			"tasks": [
				{"prompt": "Map src/loop_v1/tui: list each module and what it owns", "role": "research"},
				{"prompt": "Map src/loop_v1/swarm: the same, briefly", "role": "research"},
				{"path": "src/lib.rs", "hash": "abc"}
			]
		});
		assert_eq!(
			summary(&tasks.to_string()),
			concat!(
				"tasks 3: \"Map src/loop_v1/tui: list each module and w…\" · ",
				"\"Map src/loop_v1/swarm: the same, briefly\" · \"src/lib.rs\"",
				" · summary_only true"
			),
			"the list leads, each record by what it is, and the rest follows"
		);
	}

	#[test]
	fn the_prompt_describes_a_tool_by_its_own_words_or_its_class() {
		assert_eq!(verb("delete_file", PermissionClass::Write), "delete");
		assert_eq!(
			verb("some_mcp_tool", PermissionClass::Write),
			"change something"
		);
		assert_eq!(verb("some_mcp_tool", PermissionClass::Read), "read");
	}

	#[test]
	fn a_refusal_names_the_tool_and_whose_it_was() {
		let DispatchAction::Deny(report) = refuse("grep", "the user refused it".into(), true)
		else {
			panic!("a refusal denies");
		};
		assert_eq!(report.kind, ErrorKind::Denied);
		assert_eq!(
			report.message,
			"grep did not run: the user refused it. Do not call it again unless the user asks \
			 for it."
		);
		assert!(!report.is_retryable());
	}
}
