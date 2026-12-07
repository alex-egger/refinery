//! Reusable interactive-session helpers: slash outcomes, prompt dispatch, and notes.

use std::{
	collections::{HashSet, VecDeque},
	sync::Arc,
};

use ratatui::{
	style::{Modifier, Style},
	text::{Line, Span},
};
use rig::{Agent, message::Message};

use crate::{
	Result,
	loop_v1::{
		agent::{
			commands::{
				ParsedCommand, SlashOutcome, handle_paste_command, handle_slash_command,
				parse_slash_command,
			},
			turn::ActiveTurn,
		},
		budget::{GLOBAL_BUDGET, SharedBudget},
		dotenv::Provider,
		mentions::shell_preamble,
		model::ModelSpec,
		session::SessionScope,
		swarm::delegate,
		tui::{
			Composer, InlineTui, SessionId, Verbosity,
			theme::{ACCENT_OK, BRAND_CYAN, TEXT_BODY, format_tokens},
		},
	},
};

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
			shell_notes: Vec::new(),
			memory_preamble: String::new(),
			session_cost: 0.0,
			session_tokens: 0,
			session_cached_tokens: 0,
			auto_verify_used: false,
			pending_bg_wakeups: Vec::new(),
			announced_bg_wakeups: HashSet::new(),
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
) -> Option<std::result::Result<SessionId, String>> {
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
			.map_err(|_| format!("invalid tab id '{target}'; expected a numeric session id"))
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
}

/// An MCP change waiting for the active turns to drain.
#[derive(Debug)]
pub(super) enum McpToggle {
	On(String),
	Off(String),
}

/// Dispatch a slash command and apply its session-level effect (quit, deferred model
/// switch, steering, or queue edit) exactly once for both slash input paths.
#[allow(clippy::too_many_arguments)]
pub(super) async fn handle_command_input<'a>(
	raw: &str,
	agent: &'a Agent,
	tui: &mut InlineTui,
	messages: &mut Vec<Message>,
	verbosity: &mut Verbosity,
	current_model: &ModelSpec,
	provider: Provider,
	tool_names: &[String],
	mcp_connected: &[(String, usize)],
	mcp_stopped: &[String],
	composer: &mut Composer,
	queued_prompts: &mut VecDeque<String>,
	pending_model_switch: &mut Option<ModelSpec>,
	other_turns_active: bool,
	active_turn: &mut Option<ActiveTurn<'a>>,
) -> Result<SessionAction> {
	// `/paste` reads an image for the draft, which only this caller has in reach.
	if let ParsedCommand::Paste(arg) = parse_slash_command(raw) {
		handle_paste_command(arg, tui, composer, provider).await?;
		return Ok(SessionAction::Continue);
	}
	match handle_slash_command(
		raw,
		tui,
		messages,
		verbosity,
		current_model,
		provider,
		tool_names,
		mcp_connected,
		mcp_stopped,
		queued_prompts,
	)
	.await?
	{
		SlashOutcome::Continue => {}
		SlashOutcome::Quit => return Ok(SessionAction::Quit),
		SlashOutcome::SwitchModel(m) => {
			if active_turn.is_some() || other_turns_active {
				tui.commit_system_note(
					"model switch queued",
					vec![Line::from(Span::styled(
						format!("will switch to '{m}' as soon as all active turns finish"),
						Style::default().fg(TEXT_BODY),
					))],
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
		SlashOutcome::Steer(msg) => {
			let prompt = format!("[USER STEERING DIRECTIVE]: {msg}");
			if pending_model_switch.is_some() && active_turn.is_none() {
				queued_prompts.push_front(prompt);
			} else {
				enqueue_or_start(
					prompt,
					agent,
					tui,
					messages,
					*verbosity,
					&mut Vec::new(),
					// A steering directive is sent as it is: no image goes with it.
					&mut Composer::default(),
					active_turn,
					queued_prompts,
					&mut String::new(),
					true,
				)?;
			}
		}
		SlashOutcome::QueueEdit => {
			if let Some(p) = queued_prompts.pop_back() {
				composer.insert_paste(&p);
				tui.commit_system_note(
					"queue edit",
					vec![Line::from(Span::styled(
						"popped queued prompt back into composer",
						Style::default().fg(BRAND_CYAN),
					))],
				)?;
			} else {
				tui.commit_error("cannot edit: queue is empty")?;
			}
		}
	}

	Ok(SessionAction::Continue)
}

/// Queue a prompt for the next turn, or start it now when no turn is active.
/// Start a turn for `prompt`, or queue it behind the one running. When it starts at once it
/// takes what goes with it from `composer`: the images read from the clipboard.
#[allow(clippy::too_many_arguments)]
pub(super) fn enqueue_or_start<'a>(
	prompt: String,
	agent: &'a Agent,
	tui: &mut InlineTui,
	messages: &[Message],
	verbosity: Verbosity,
	shell_notes: &mut Vec<String>,
	composer: &mut Composer,
	active_turn: &mut Option<ActiveTurn<'a>>,
	queued_prompts: &mut VecDeque<String>,
	memory: &mut String,
	front: bool,
) -> Result<()> {
	if active_turn.is_some() {
		if front {
			queued_prompts.push_front(prompt);
		} else {
			queued_prompts.push_back(prompt);
		}
	} else {
		// What the model reads before the prompt and the screen never shows: the notes earlier
		// sessions left for a tab's first prompt, then the `$` runs since the last turn.
		let turn = ActiveTurn::start(
			agent,
			tui,
			prompt,
			format!("{memory}{}", shell_preamble(shell_notes)),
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
	tui: &mut InlineTui,
	message_count: usize,
	session_tokens: u64,
	session_cost: f64,
) -> Result<()> {
	tui.commit_system_note(
		"session summary",
		vec![Line::from(vec![
			Span::styled(
				format!(
					"messages: {} · total tokens: {} · total spend: ",
					message_count,
					format_tokens(session_tokens)
				),
				Style::default().fg(TEXT_BODY),
			),
			Span::styled(
				format!("${session_cost:.5}"),
				Style::default().fg(ACCENT_OK).add_modifier(Modifier::BOLD),
			),
		])],
	)?;

	Ok(())
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn persistent_sessions_keep_independent_history_queues_and_drafts() {
		let mut main = SessionState::new(MAIN_SESSION_ID, "main", Verbosity::Compact);
		let mut other = SessionState::new(2, "research", main.verbosity);
		main.messages.push(Message::user("main history"));
		main.queued_prompts.push_back("main queued".to_string());
		other.composer.insert_paste("other draft");

		assert_eq!(other.verbosity, Verbosity::Compact);
		assert!(other.messages.is_empty());
		assert!(other.queued_prompts.is_empty());
		assert!(main.composer.is_empty());
		assert_eq!(other.title, "research");
		assert!(!Arc::ptr_eq(&main.scope.budget, &other.scope.budget));
		assert!(!Arc::ptr_eq(
			&main.scope.workspace.as_ref().unwrap().verify,
			&other.scope.workspace.as_ref().unwrap().verify
		));
	}

	#[test]
	fn usage_and_model_switch_queues_remain_session_local() {
		let mut main = SessionState::new(MAIN_SESSION_ID, "main", Verbosity::Compact);
		let mut other = SessionState::new(2, "research", Verbosity::Compact);
		main.record_usage(100, 0.25);
		other.record_usage(40, 0.10);
		assert_eq!(main.session_tokens, 100);
		assert_eq!(other.session_tokens, 40);
		assert_eq!(main.session_cost, 0.25);
		assert_eq!(other.session_cost, 0.10);

		assert!(
			main.prompt_or_queue_for_model_switch("after switch".to_string(), true)
				.is_none()
		);
		assert_eq!(
			main.queued_prompts.back().map(String::as_str),
			Some("after switch")
		);
		assert_eq!(
			other
				.prompt_or_queue_for_model_switch("start now".to_string(), false)
				.as_deref(),
			Some("start now")
		);
		assert!(other.queued_prompts.is_empty());
	}

	#[test]
	fn close_parsing_never_turns_an_invalid_id_into_close_active() {
		assert_eq!(tab_close_target("/tabclose", 7), Some(Ok(7)));
		assert_eq!(tab_close_target("/tab close 3", 7), Some(Ok(3)));
		assert!(tab_close_target("/tabclose nope", 7).unwrap().is_err());
		assert!(tab_close_target("/tab close nope", 7).unwrap().is_err());
		assert_eq!(tab_close_target("/tabnext", 7), None);
		assert!(is_tab_list_command("/tabs"));
		assert!(is_tab_list_command("/tab list"));
		assert!(is_tab_new_command("/tab new research"));
		assert!(is_tab_jump_command("/tabjump"));
		assert!(is_tab_jump_command("/tab wait"));
		assert!(!is_tab_jump_command("/tabnext"));
	}

	#[test]
	fn close_guard_reports_work_that_would_be_lost() {
		let mut state = SessionState::new(2, "research", Verbosity::Verbose);
		state.queued_prompts.push_back("queued".to_string());
		state.composer.insert_paste("draft");
		state.pending_bg_wakeups.push(9);
		let reason = state.close_block_reason(false, true, 2, 1, true).unwrap();
		for expected in [
			"turn is still running",
			"1 prompt(s) are queued",
			"non-empty draft",
			"2 active and 1 queued",
			"waiting to be synthesized",
			"swarm job is still running",
		] {
			assert!(
				reason.contains(expected),
				"missing {expected:?} in {reason:?}"
			);
		}
		assert!(
			SessionState::new(1, "main", Verbosity::Verbose)
				.close_block_reason(true, false, 0, 0, false)
				.unwrap()
				.contains("last tab")
		);
	}

	#[test]
	fn legacy_background_origin_is_main_without_rewriting_explicit_origins() {
		assert_eq!(origin_session_id(None), MAIN_SESSION_ID);
		assert_eq!(origin_session_id(Some(1)), MAIN_SESSION_ID);
		assert_eq!(origin_session_id(Some(42)), 42);
	}
}
