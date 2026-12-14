//! What each tool does to a workspace, and what the user has said about it.
//!
//! [`PermissionHook`] asks the user before any of them runs, unless they have already answered
//! for that tool. An answer holds for the run and is never written down. A grant the user keeps
//! explicitly, with `/permissions always <tool>`, is written to the workspace's file
//! ([`store`]) and holds from one start to the next.
//!
//! The parts: the base's `tool_class` says what each tool is (its class, its verb), rules
//! holds the answers of this run and the grants that are kept, store the file the kept grants
//! live in, summary the one line about a call's arguments.

use std::{collections::BTreeSet, time::Duration};

use rig::{
	ErrorKind, ErrorReport,
	agent::{AgentHook, DispatchAction, DispatchEvent, HookContext, StepEventKind},
	effect::EffectKind,
};

mod rules;
mod store;
mod summary;

pub use refinery_base::{Group, PermissionClass, SHELL, class_of, class_of_server_tool, verb};
pub use rules::{Rule, answer, answered, class_rule, forget, kept, rule_for};
pub use store::{always, grants_path, load, take_back, take_back_all, take_notice};
use summary::summary;

use crate::workspace::{current_interactive_session, current_task_context};
use refinery_memory::ToolMarks;

/// The answers and the grant file are one table for the whole process, so the tests that change
/// them take turns on this lock.
#[cfg(test)]
pub(crate) fn rules_turn() -> std::sync::MutexGuard<'static, ()> {
	static TAKE_TURNS: std::sync::Mutex<()> = std::sync::Mutex::new(());
	TAKE_TURNS.lock().unwrap_or_else(|error| error.into_inner())
}

use super::approval::{ApprovalDecision, approve_tool_requests, request_tool_approval};

/// How long a call waits for the user's answer. A person has to read it; past this it is refused.
const APPROVAL_WAIT: Duration = Duration::from_secs(600);

/// How a tool with a line of its own says what a call is about, made of the call's arguments.
type Describe = fn(&str) -> Option<String>;

/// Asks the user before a root session's tool call runs.
///
/// It rides on the root agent only. A `shell` command asks inside the tool and is left alone
/// here, so nothing is asked twice. A worker's calls run under the launch the user approved, and
/// a run with no one to ask goes as it did before.
#[derive(Clone)]
pub struct PermissionHook {
	server: rig::tool::server::ToolServerHandle,
	/// The names of the tools the connected MCP servers advertise, set by
	/// [`PermissionHook::with_server_tools`] where the agent is built, so a call can be told
	/// from a tool of ours that answers to the same name.
	server_tools: BTreeSet<String>,
	/// The tools with a line of their own: `(tool name, describe)` pairs, added by
	/// [`PermissionHook::with_line`].
	lines: Vec<(&'static str, Describe)>,
}

impl PermissionHook {
	pub fn new(server: rig::tool::server::ToolServerHandle) -> Self {
		Self {
			server,
			server_tools: BTreeSet::new(),
			lines: Vec::new(),
		}
	}

	/// The names the connected MCP servers advertise. Set where the agent is built, since the
	/// catalog lives beside the hub and this hook reads only the mounted tools' names.
	pub fn with_server_tools(mut self, tools: Vec<String>) -> Self {
		self.server_tools = tools.into_iter().collect();
		self
	}

	/// A tool whose calls say what they are about beyond the summary of their arguments.
	pub fn with_line(
		mut self,
		tool: &'static str,
		describe: fn(&str) -> Option<String>,
	) -> Self {
		self.lines.push((tool, describe));
		self
	}

	/// The class of a call. A tool that belongs to a server keeps the server's own name, and
	/// never takes a class from the native table: the server's declared read-only is a read,
	/// anything else is a write, and a name that collides with one of ours is a write whatever
	/// the server says (said where the server connects). A tool of ours is what the table says
	/// it is, and any other name of unknown effect is held to the stricter answer.
	fn class(&self, tool: &str) -> PermissionClass {
		let declared = self
			.server
			.snapshot()
			.definitions()
			.iter()
			.find(|definition| definition.name.as_str() == tool)
			.is_some_and(|definition| definition.annotations.read_only());
		if self.server_tools.contains(tool) {
			return class_of_server_tool(tool, declared);
		}
		class_of(tool).unwrap_or(if declared {
			PermissionClass::Read
		} else {
			PermissionClass::Write
		})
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
		// A tool with a line of its own says what the call is about beyond its arguments; the
		// summary of the arguments covers the rest.
		let about = about_for(&self.lines, name, args);
		let wait = match request_tool_approval(session, name, class, about.clone()) {
			Ok(wait) => {
				*asked = true;
				wait
			}
			Err(reason) => return refuse(name, reason.to_string(), false),
		};
		let resolution = match tokio::time::timeout(APPROVAL_WAIT, wait.wait()).await {
			Ok(Ok(resolution)) => resolution,
			Ok(Err(error)) => return refuse(name, error.to_string(), false),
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
				// Settled by what the user read: the same tool and the same arguments as
				// shown. A call of the tool with other arguments still asks for itself.
				approve_tool_requests(name, &about);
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

/// The line shown for a call: the first tool of `lines` that has a line of its own says what
/// the call is about, and when there is no pair, or it answers nothing, the summary of the
/// arguments says it. Free of the server, so a test can ask it directly.
fn about_for(lines: &[(&'static str, Describe)], tool: &str, args: &str) -> String {
	lines
		.iter()
		.find(|(name, _)| *name == tool)
		.and_then(|(_, describe)| describe(args))
		.unwrap_or_else(|| summary(args))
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
mod tests;
