//! Reusable interactive-session helpers: slash outcomes, prompt dispatch, and notes.

use std::{
	collections::{HashSet, VecDeque},
	sync::Arc,
};

use ratatui::text::Line;
use rig::{Agent, message::Message};

use crate::{
	commands::{
		CommandCtx, ParsedCommand, SlashOutcome, handle_paste_command, handle_slash_command,
		parse_slash_command,
	},
	conversation::Conversation,
	mentions::shell_preamble,
	mode::Mode,
	turn::ActiveTurn,
};
use refinery_base::Error;
use refinery_base::ModelSpec;
use refinery_base::error::Context as _;
use refinery_base::{Result, dotenv::Provider};
use refinery_budget::{GLOBAL_BUDGET, SharedBudget};
use refinery_swarm::delegate;
use refinery_tools::session::SessionScope;
use refinery_tui::cards::{accent, body, ok_bold};
use refinery_tui::{Composer, FrontEnd, SessionId, Verbosity, theme::format_tokens};

pub(super) const MAIN_SESSION_ID: SessionId = 1;

/// Durable state for one interactive tab. Active streams deliberately live outside this
/// structure: this state survives agent rebuilds, while turns borrow the current `rig::Agent`.
pub(super) struct SessionState {
	pub id: SessionId,
	/// Stable origin, budget, workspace, and verification state for this tab.
	pub scope: SessionScope,
	pub title: String,
	pub messages: Vec<Message>,
	pub composer: Composer,
	pub queued_prompts: VecDeque<String>,
	pub verbosity: Verbosity,
	/// The mode this tab answers in, if any: a paragraph in front of every prompt it sends.
	pub mode: Option<Mode>,
	/// `$` commands the user ran with nothing asked of the model. They go in front of the next
	/// prompt, where the model reads them.
	pub shell_notes: Vec<String>,
	/// Notes from earlier sessions that match a tab's first prompt. Like `shell_notes`, the model
	/// reads them in front of the prompt and the screen shows nothing of them.
	pub memory_preamble: String,
	pub session_cost: f64,
	pub session_tokens: u64,
	pub session_cached_tokens: u64,
	pub auto_verify_used: bool,
	pub pending_bg_wakeups: Vec<usize>,
	pub announced_bg_wakeups: HashSet<usize>,
	/// The tab's conversation as the memory file keeps it, so that `/resume` can take it up.
	pub conversation: Conversation,
}

impl SessionState {
	pub fn new(id: SessionId, title: impl Into<String>, verbosity: Verbosity) -> Self {
		let budget = Arc::new(SharedBudget::new(GLOBAL_BUDGET.snapshot()));
		let scope = SessionScope::interactive(id, budget);
		Self {
			id,
			scope,
			title: title.into(),
			messages: Vec::new(),
			composer: Composer::default(),
			queued_prompts: VecDeque::new(),
			verbosity,
			mode: None,
			shell_notes: Vec::new(),
			memory_preamble: String::new(),
			session_cost: 0.0,
			session_tokens: 0,
			session_cached_tokens: 0,
			auto_verify_used: false,
			pending_bg_wakeups: Vec::new(),
			announced_bg_wakeups: HashSet::new(),
			conversation: Conversation::new(),
		}
	}

	pub fn record_usage(&mut self, tokens: u64, cost: f64) {
		self.session_tokens = self.session_tokens.saturating_add(tokens);
		self.session_cost += cost;
	}

	/// Return the prompt for immediate submission, or queue it behind a global model switch.
	pub fn prompt_or_queue_for_model_switch(
		&mut self,
		prompt: String,
		model_switch_pending: bool,
	) -> Option<String> {
		if model_switch_pending {
			self.queued_prompts.push_back(prompt);
			None
		} else {
			Some(prompt)
		}
	}

	/// Explain every condition that makes closing this tab unsafe. The host separately checks
	/// for an active turn and live swarm jobs, whose lifetimes cannot be stored in this state.
	pub fn close_block_reason(
		&self,
		is_last: bool,
		has_active_turn: bool,
		active_subagents: usize,
		queued_subagents: usize,
		has_live_swarm_jobs: bool,
	) -> Option<String> {
		let mut reasons = Vec::new();
		if is_last {
			reasons.push("the last tab cannot be closed".to_string());
		}
		if has_active_turn {
			reasons.push("a turn is still running".to_string());
		}
		if !self.queued_prompts.is_empty() {
			reasons.push(format!(
				"{} prompt(s) are queued",
				self.queued_prompts.len()
			));
		}
		if !self.composer.is_empty() {
			reasons.push("the composer has a non-empty draft".to_string());
		}
		if active_subagents > 0 || queued_subagents > 0 {
			reasons.push(format!(
				"{active_subagents} active and {queued_subagents} queued subagent(s) are attributed to it"
			));
		}
		if !self.pending_bg_wakeups.is_empty() {
			reasons.push("completed background work is waiting to be synthesized".to_string());
		}
		if has_live_swarm_jobs {
			reasons.push("a deferred swarm job is still running".to_string());
		}
		(!reasons.is_empty()).then(|| reasons.join("; "))
	}
}

/// Legacy unattributed workers and jobs belong to the original main tab.
pub(super) fn origin_session_id(origin: Option<SessionId>) -> SessionId {
	origin.unwrap_or(MAIN_SESSION_ID)
}

/// Per-tab subagent counts, including legacy unattributed records in main only.
pub(super) fn subagent_counts_for_session(session: SessionId) -> (usize, usize, usize) {
	let mut counts = delegate::SubagentRecord::session_subagent_counts(session);
	if session == MAIN_SESSION_ID {
		for record in delegate::list_subagent_records()
			.into_iter()
			.filter(|record| record.interactive_session.is_none())
		{
			match record.status.as_str() {
				"running" => counts.0 += 1,
				"queued" => counts.1 += 1,
				"completed" => counts.2 += 1,
				_ => {}
			}
		}
	}
	counts
}

/// Parse the two close spellings before Workbench applies an action. Invalid explicit IDs must
/// not degrade into Workbench's `None` (close-active) representation.
pub(super) fn tab_close_target(
	raw: &str,
	active: SessionId,
) -> Option<std::result::Result<SessionId, Error>> {
	let (verb, rest) = raw
		.trim()
		.split_once(char::is_whitespace)
		.map(|(verb, rest)| (verb, rest.trim()))
		.unwrap_or((raw.trim(), ""));
	let target = match verb {
		"/tabclose" => Some(rest),
		"/tab" => {
			let (sub, arg) = rest
				.split_once(char::is_whitespace)
				.map(|(sub, arg)| (sub, arg.trim()))
				.unwrap_or((rest, ""));
			(sub == "close").then_some(arg)
		}
		_ => None,
	}?;
	Some(if target.is_empty() {
		Ok(active)
	} else {
		target
			.parse::<SessionId>()
			.explained(|_| format!("invalid tab id '{target}'; expected a numeric session id"))
	})
}

pub(super) fn is_tab_list_command(raw: &str) -> bool {
	let raw = raw.trim();
	raw == "/tabs"
		|| raw == "/tab"
		|| raw
			.strip_prefix("/tab")
			.is_some_and(|rest| rest.trim() == "list")
}

pub(super) fn is_tab_jump_command(raw: &str) -> bool {
	let raw = raw.trim();
	raw == "/tabjump" || raw == "/tab jump" || raw == "/tab wait"
}

pub(super) fn is_tab_new_command(raw: &str) -> bool {
	let raw = raw.trim();
	raw == "/tabnew"
		|| raw.starts_with("/tabnew ")
		|| raw == "/tab new"
		|| raw.starts_with("/tab new ")
}

/// What the event loop must do after a slash command has been applied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum SessionAction {
	Continue,
	Quit,
	DiscoverMcp(String),
	OffMcp(String),
	AllowMcp(String),
}

/// An MCP change waiting for the active turns to drain.
#[derive(Debug)]
pub(super) enum McpToggle {
	On(String),
	Off(String),
	Allow(String),
}

/// One raw slash command, every session surface it may edit, and the agent facts the command
/// handlers read. The agent and the turns borrowing it outlive the borrows taken here.
pub(super) struct CommandInput<'a, 'b> {
	pub raw: &'b str,
	pub agent: &'a Agent,
	pub tui: &'b mut dyn FrontEnd,
	pub messages: &'b mut Vec<Message>,
	pub verbosity: &'b mut Verbosity,
	pub mode: &'b mut Option<Mode>,
	pub current_model: &'b ModelSpec,
	pub provider: Provider,
	pub tool_names: &'b [String],
	pub mcp_connected: &'b [(String, usize)],
	pub mcp_stopped: &'b [String],
	pub composer: &'b mut Composer,
	pub queued_prompts: &'b mut VecDeque<String>,
	pub pending_model_switch: &'b mut Option<ModelSpec>,
	pub pending_secret: &'b mut Option<refinery_tui::SecretPrompt>,
	pub other_turns_active: bool,
	pub active_turn: &'b mut Option<ActiveTurn<'a>>,
	pub conversation: &'b mut Conversation,
}

/// Dispatch a slash command and apply its session-level effect (quit, deferred model
/// switch, steering, or queue edit) exactly once for both slash input paths.
pub(super) async fn handle_command_input<'a, 'b>(
	input: CommandInput<'a, 'b>,
) -> Result<SessionAction> {
	let CommandInput {
		raw,
		agent,
		tui,
		messages,
		verbosity,
		mode,
		current_model,
		provider,
		tool_names,
		mcp_connected,
		mcp_stopped,
		composer,
		queued_prompts,
		pending_model_switch,
		pending_secret,
		other_turns_active,
		active_turn,
		conversation,
	} = input;
	// `/paste` reads an image for the draft, which only this caller has in reach.
	if let ParsedCommand::Paste(arg) = parse_slash_command(raw) {
		handle_paste_command(arg, tui, composer, provider).await?;
		return Ok(SessionAction::Continue);
	}
	// Scoped so the borrows inside `ctx` end before the arms below touch `tui` again.
	let outcome = {
		let mut ctx = CommandCtx {
			tui: &mut *tui,
			messages: &mut *messages,
			verbosity: &mut *verbosity,
			current_model,
			provider,
			tool_names,
			mcp_connected,
			mcp_stopped,
			queued_prompts: &mut *queued_prompts,
			conversation: &mut *conversation,
		};
		handle_slash_command(raw, &mut ctx).await?
	};
	match outcome {
		SlashOutcome::Continue => {}
		SlashOutcome::AskKey(prompt) => {
			// The prompt has the keyboard until it is answered; the loop draws it.
			*pending_secret = Some(prompt);
		}
		SlashOutcome::Quit => return Ok(SessionAction::Quit),
		SlashOutcome::SwitchModel(m) => {
			if active_turn.is_some() || other_turns_active {
				tui.commit_system_note(
					"model switch queued",
					vec![Line::from(body(format!(
						"will switch to '{m}' as soon as all active turns finish"
					)))],
				)?;
			}
			*pending_model_switch = Some(m);
		}
		SlashOutcome::DiscoverMcp(target) => {
			if active_turn.is_some() || other_turns_active {
				tui.commit_system_note(
					"MCP discovery queued",
					vec![Line::from(
						"active turns must drain before schemas can refresh",
					)],
				)?;
			}
			return Ok(SessionAction::DiscoverMcp(target));
		}
		SlashOutcome::OffMcp(target) => {
			if active_turn.is_some() || other_turns_active {
				tui.commit_system_note(
					"MCP shutdown queued",
					vec![Line::from(
						"active turns must drain before schemas can refresh",
					)],
				)?;
			}
			return Ok(SessionAction::OffMcp(target));
		}
		SlashOutcome::AllowMcp(target) => {
			if active_turn.is_some() || other_turns_active {
				tui.commit_system_note(
					"MCP allow queued",
					vec![Line::from(
						"active turns must drain before a held server can be started",
					)],
				)?;
			}
			return Ok(SessionAction::AllowMcp(target));
		}
		SlashOutcome::Steer(msg) => {
			let prompt = format!("[USER STEERING DIRECTIVE]: {msg}");
			if pending_model_switch.is_some() && active_turn.is_none() {
				queued_prompts.push_front(prompt);
			} else {
				enqueue_or_start(PromptStart {
					prompt,
					agent,
					tui: &mut *tui,
					messages: &messages[..],
					verbosity: *verbosity,
					shell_notes: &mut Vec::new(),
					// A steering directive is sent as it is: no image goes with it.
					composer: &mut Composer::default(),
					active_turn: &mut *active_turn,
					queued_prompts: &mut *queued_prompts,
					memory: &mut String::new(),
					front: true,
					mode: *mode,
				})?;
			}
		}
		SlashOutcome::Mode(next, goal) => {
			*mode = next;
			if let Some(goal) = goal {
				// A model switch waiting for its turn takes the prompt with it: the goal is
				// answered under the new model, as the first prompt of the tab would be.
				if pending_model_switch.is_some() && active_turn.is_none() {
					queued_prompts.push_front(goal);
				} else {
					enqueue_or_start(PromptStart {
						prompt: goal,
						agent,
						tui: &mut *tui,
						messages: &messages[..],
						verbosity: *verbosity,
						shell_notes: &mut Vec::new(),
						// A goal is sent as it is: no image goes with it.
						composer: &mut Composer::default(),
						active_turn: &mut *active_turn,
						queued_prompts: &mut *queued_prompts,
						memory: &mut String::new(),
						front: true,
						mode: *mode,
					})?;
				}
			}
		}
		SlashOutcome::QueueEdit => {
			if let Some(p) = queued_prompts.pop_back() {
				composer.insert_paste(&p);
				tui.commit_system_note(
					"queue edit",
					vec![Line::from(accent(
						"popped queued prompt back into composer",
					))],
				)?;
			} else {
				tui.commit_error("cannot edit: queue is empty")?;
			}
		}
	}

	Ok(SessionAction::Continue)
}

/// The prompt to send and the surfaces it takes from: everything a turn needs to start now, or
/// to wait in the queue behind the one already running.
pub(super) struct PromptStart<'a, 'b> {
	pub prompt: String,
	pub agent: &'a Agent,
	pub tui: &'b mut dyn FrontEnd,
	pub messages: &'b [Message],
	pub verbosity: Verbosity,
	pub shell_notes: &'b mut Vec<String>,
	pub composer: &'b mut Composer,
	pub active_turn: &'b mut Option<ActiveTurn<'a>>,
	pub queued_prompts: &'b mut VecDeque<String>,
	pub memory: &'b mut String,
	pub front: bool,
	pub mode: Option<Mode>,
}

/// Queue a prompt for the next turn, or start it now when no turn is active.
/// Start a turn for `prompt`, or queue it behind the one running. When it starts at once it
/// takes what goes with it from `composer`: the images read from the clipboard.
pub(super) fn enqueue_or_start<'a, 'b>(start: PromptStart<'a, 'b>) -> Result<()> {
	let PromptStart {
		prompt,
		agent,
		tui,
		messages,
		verbosity,
		shell_notes,
		composer,
		active_turn,
		queued_prompts,
		memory,
		front,
		mode,
	} = start;
	if active_turn.is_some() {
		if front {
			queued_prompts.push_front(prompt);
		} else {
			queued_prompts.push_back(prompt);
		}
	} else {
		// What the model reads before the prompt and the screen never shows: the mode this
		// tab answers in, the notes earlier sessions left for a tab's first prompt, then the
		// `$` runs since the last turn.
		let turn = ActiveTurn::start(
			agent,
			tui,
			prompt,
			format!(
				"{}{memory}{}",
				Mode::preamble(mode),
				shell_preamble(shell_notes)
			),
			verbosity,
			composer.take_attachments(),
			messages,
		)?;
		shell_notes.clear();
		memory.clear();
		*active_turn = Some(turn);
	}

	Ok(())
}

/// Commit the end-of-session accounting note.
pub(super) fn commit_session_summary(
	tui: &mut dyn FrontEnd,
	message_count: usize,
	session_tokens: u64,
	session_cost: f64,
) -> Result<()> {
	tui.commit_system_note(
		"session summary",
		vec![Line::from(vec![
			body(format!(
				"messages: {} · total tokens: {} · total spend: ",
				message_count,
				format_tokens(session_tokens)
			)),
			ok_bold(format!("${session_cost:.5}")),
		])],
	)?;

	Ok(())
}

#[cfg(test)]
mod tests;
