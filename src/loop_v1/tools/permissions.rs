//! What each tool does to a workspace, and what the user has said about it this run.
//!
//! [`PermissionHook`] asks the user before any of them runs, unless they have already answered
//! for that tool. An answer holds for the run; it is never written to disk.
//!
//! The parts: [`classes`] says what each tool is (its class, its verb), [`rules`] holds the
//! answers of this run, [`summary`] the one line about a call's arguments.

use std::time::Duration;

use rig::{
	ErrorKind, ErrorReport,
	agent::{AgentHook, DispatchAction, DispatchEvent, HookContext, StepEventKind},
	effect::EffectKind,
};

mod classes;
mod rules;
mod summary;

pub(crate) use classes::{Group, PermissionClass, class_of, verb};
pub(crate) use rules::{Rule, answer, answered, class_rule, forget, rule_for};
use summary::summary;

use crate::loop_v1::{
	memory::ToolMarks,
	tools::workspace::{current_interactive_session, current_task_context},
};

use super::approval::{ApprovalDecision, approve_tool_requests, request_tool_approval};

/// The one tool with a prompt of its own. It is arbitrary, so it asks every time.
pub(crate) const SHELL: &str = "shell";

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
pub(crate) struct PermissionHook {
	server: rig::tool::server::ToolServerHandle,
	/// The tools with a line of their own: `(tool name, describe)` pairs, added by
	/// [`PermissionHook::with_line`].
	lines: Vec<(&'static str, Describe)>,
}

impl PermissionHook {
	pub(crate) fn new(server: rig::tool::server::ToolServerHandle) -> Self {
		Self {
			server,
			lines: Vec::new(),
		}
	}

	/// A tool whose calls say what they are about beyond the summary of their arguments.
	pub(crate) fn with_line(
		mut self,
		tool: &'static str,
		describe: fn(&str) -> Option<String>,
	) -> Self {
		self.lines.push((tool, describe));
		self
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
		// A tool with a line of its own says what the call is about beyond its arguments; the
		// summary of the arguments covers the rest.
		let about = about_for(&self.lines, name, args);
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
mod tests {
	use super::*;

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

	/// A stand-in line of a tool's own: it answers for any arguments but the empty object.
	fn the_line(args: &str) -> Option<String> {
		(args != "{}").then(|| "the image drawn".to_string())
	}

	#[test]
	fn a_tool_with_a_line_of_its_own_gets_it_and_the_summary_covers_the_rest() {
		let lines = vec![("image_gen", the_line as Describe)];
		// A tool with a line of its own gets it.
		assert_eq!(
			about_for(&lines, "image_gen", r#"{"prompt":"a red fox"}"#),
			"the image drawn"
		);
		// Any other tool gets what the summary of the arguments gives.
		assert_eq!(
			about_for(&lines, "grep", r#"{"pattern":"TODO"}"#),
			"pattern TODO"
		);
		// A tool whose line answers nothing gets the summary too.
		assert_eq!(about_for(&lines, "image_gen", "{}"), "");
	}
}
