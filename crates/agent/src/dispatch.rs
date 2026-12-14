//! Command dispatch: workbench verbs first, then the slash-command handler.

use ratatui::text::Line;

use rig::Agent;

use refinery_base::ModelSpec;
use refinery_base::{Result, dotenv::Provider};
use refinery_tools::session::with_session_scope;
use refinery_tui::{FrontEnd, SecretPrompt};

use super::{
	commands::{ParsedCommand, parse_slash_command},
	resume, session, swarm_commands,
	turns::{SessionTurn, restore_session_turn, take_session_turn, turn_index},
	workbench_sync::{commit_tab_list, sync_tab_metadata, sync_workbench_sessions},
};

/// Handle Workbench commands before the ordinary slash dispatcher. Returns false only when the
/// command is not a Workbench verb. Close is validated before Workbench can remove any state.
fn try_handle_workbench_command(
	raw: &str,
	tui: &mut dyn FrontEnd,
	sessions: &mut Vec<session::SessionState>,
	turns: &mut Vec<SessionTurn<'_>>,
) -> Result<bool> {
	let before_active = tui.workbench().active_id();
	let before_output = tui.output_session();
	let before_len = tui.workbench().tabs().len();
	let before_unread = tui.workbench().unread_total();
	// What a jump could reach before the command runs: nothing, when no other tab waits.
	let waited_elsewhere = tui.workbench().waiting_elsewhere();
	let inherited_verbosity = sessions
		.iter()
		.find(|state| state.id == before_active)
		.map(|state| state.verbosity)
		.unwrap_or_default();
	tui.set_output_session(before_active);

	let close_target = match session::tab_close_target(raw, before_active) {
		Some(Ok(target)) => Some(target),
		Some(Err(error)) => {
			tui.commit_error(&error.to_string())?;
			return Ok(true);
		}
		None => None,
	};
	if let Some(target) = close_target {
		let Some(index) = sessions.iter().position(|state| state.id == target) else {
			tui.commit_error(&format!("cannot close unknown tab #{target}"))?;
			return Ok(true);
		};
		let (active, queued, _) = session::subagent_counts_for_session(target);
		let reason = sessions[index].close_block_reason(
			sessions.len() <= 1,
			turn_index(turns, target).is_some(),
			active,
			queued,
			swarm_commands::session_has_live_swarm_jobs(target),
		);
		if let Some(reason) = reason {
			tui.commit_system_note(
				"tab close refused",
				vec![Line::from(format!(
					"tab #{target} is still in use: {reason}"
				))],
			)?;
			return Ok(true);
		}
	}

	if !tui.workbench_mut().handle_command(raw) {
		return Ok(false);
	}

	if let Some(target) = close_target
		&& !tui.workbench().tabs().iter().any(|tab| tab.id == target)
	{
		// Workbench's internal close is the single applied action. Only after it succeeds do
		// we remove the corresponding persistent state and transcript.
		if target != before_active
			&& tui
				.workbench()
				.tabs()
				.iter()
				.any(|tab| tab.id == before_active)
		{
			tui.workbench_mut().select(before_active);
		}
		if let Some(index) = sessions.iter().position(|state| state.id == target) {
			sessions.remove(index);
		}
		tui.remove_output_session(target);
		// A closed tab's analyst session goes with it, so a tab that later takes the id is not
		// born talking to an analyst.
		super::commands::chain::leave(target);
	}

	sync_workbench_sessions(tui, sessions, inherited_verbosity);
	let after_active = tui.workbench().active_id();
	if before_output != after_active || tui.output_session() != after_active {
		tui.set_output_session(after_active);
	}
	// The switch is where the taken-up tab's unread mark is cleared, so the window title the
	// notice raised is settled here too: the count still unread, or the name when nothing is.
	// With the bell off, a notice never raised a title, and nothing is written to settle one.
	let unread = tui.workbench().unread_total();
	if tui.bell_enabled() && (before_active != after_active || before_unread != unread) {
		tui.settle_unread_title(unread)?;
	}
	if session::is_tab_new_command(raw) && tui.workbench().tabs().len() == before_len {
		tui.commit_error("could not create tab: the Workbench tab limit has been reached")?;
	}
	if session::is_tab_list_command(raw) {
		sync_tab_metadata(tui, sessions, turns);
		tui.set_output_session(after_active);
		commit_tab_list(tui)?;
	}
	if session::is_tab_jump_command(raw) && waited_elsewhere.is_none() {
		let note = if tui.workbench().active_approval().is_some() {
			"the call waiting for you is in this tab"
		} else {
			"no tab is waiting for you"
		};
		tui.commit_system_note("tab jump", vec![Line::from(note)])?;
	}
	Ok(true)
}

/// One raw command and the workbench, session, and agent state it is dispatched against. The
/// agent and the turns borrowing it outlive the mutable borrows taken here.
pub(super) struct CommandDispatch<'a, 'b> {
	pub raw: &'b str,
	pub agent: &'a Agent,
	pub tui: &'b mut dyn FrontEnd,
	pub sessions: &'b mut Vec<session::SessionState>,
	pub turns: &'b mut Vec<SessionTurn<'a>>,
	pub current_model: &'b ModelSpec,
	pub provider: Provider,
	pub tool_names: &'b [String],
	pub mcp_connected: &'b [(String, usize)],
	pub mcp_stopped: &'b [String],
	pub pending_model_switch: &'b mut Option<ModelSpec>,
	pub pending_mcp: &'b mut Option<session::McpToggle>,
	pub pending_secret: &'b mut Option<SecretPrompt>,
}

pub(super) async fn dispatch_command<'a, 'b>(
	command: CommandDispatch<'a, 'b>,
) -> Result<session::SessionAction> {
	let CommandDispatch {
		raw,
		agent,
		tui,
		sessions,
		turns,
		current_model,
		provider,
		tool_names,
		mcp_connected,
		mcp_stopped,
		pending_model_switch,
		pending_mcp,
		pending_secret,
	} = command;
	let active_id = tui.workbench().active_id();
	tui.set_output_session(active_id);
	if try_handle_workbench_command(raw, tui, sessions, turns)? {
		return Ok(session::SessionAction::Continue);
	}
	// `/resume` reads the file and lands a conversation in a tab, which only here can reach.
	if let ParsedCommand::Resume(arg) = parse_slash_command(raw) {
		resume::handle(resume::ask(arg), tui, sessions, turns).await?;
		return Ok(session::SessionAction::Continue);
	}

	// Existing command helpers operate on one Option. Temporarily move only the visible tab's
	// turn out of the vector, then restore it on both success and error without cancellation.
	let mut active_turn = take_session_turn(turns, active_id);
	let active_scope = sessions
		.iter()
		.find(|state| state.id == active_id)
		.map(|state| state.scope.clone());
	let other_turns_active = !turns.is_empty();
	let result = if let Some(index) = sessions.iter().position(|state| state.id == active_id) {
		let state = &mut sessions[index];
		with_session_scope(
			state.scope.clone(),
			session::handle_command_input(session::CommandInput {
				raw,
				agent,
				tui: &mut *tui,
				messages: &mut state.messages,
				conversation: &mut state.conversation,
				verbosity: &mut state.verbosity,
				mode: &mut state.mode,
				current_model,
				provider,
				tool_names,
				mcp_connected,
				mcp_stopped,
				composer: &mut state.composer,
				queued_prompts: &mut state.queued_prompts,
				pending_model_switch: &mut *pending_model_switch,
				pending_secret: &mut *pending_secret,
				other_turns_active,
				active_turn: &mut active_turn,
			}),
		)
		.await
	} else {
		Ok(session::SessionAction::Continue)
	};
	restore_session_turn(turns, active_id, active_scope, &mut active_turn);
	match result {
		Ok(session::SessionAction::DiscoverMcp(target)) => {
			*pending_mcp = Some(session::McpToggle::On(target));
			Ok(session::SessionAction::Continue)
		}
		Ok(session::SessionAction::OffMcp(target)) => {
			*pending_mcp = Some(session::McpToggle::Off(target));
			Ok(session::SessionAction::Continue)
		}
		Ok(session::SessionAction::AllowMcp(target)) => {
			*pending_mcp = Some(session::McpToggle::Allow(target));
			Ok(session::SessionAction::Continue)
		}
		other => other,
	}
}
