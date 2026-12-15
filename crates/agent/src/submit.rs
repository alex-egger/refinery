//! Starting, cancelling, and retrying turns, and the queue that feeds them.

use rig::Agent;

use crate::mentions::shell_preamble;
use refinery_base::Result;
use refinery_tools::session::with_session_scope_sync;
use refinery_tui::{FrontEnd, SessionId};

use super::{
	commands, context, conversation, events,
	mode::Mode,
	session,
	turn::ActiveTurn,
	turns::{
		SessionTurn, active_session_index, remove_turn_with_own_scope, restore_session_turn,
		take_session_turn, turn_index,
	},
	workbench_sync::mark_unread_if_background,
};

pub(super) fn submit_prompt<'a>(
	input: String,
	agent: &'a Agent,
	tui: &mut dyn FrontEnd,
	sessions: &mut [session::SessionState],
	turns: &mut Vec<SessionTurn<'a>>,
	model_switch_pending: bool,
) -> Result<()> {
	let active_id = tui.workbench().active_id();
	tui.set_output_session(active_id);
	let mut active_turn = take_session_turn(turns, active_id);
	let active_scope = sessions
		.iter()
		.find(|state| state.id == active_id)
		.map(|state| state.scope.clone());
	let result = if let Some(index) = sessions.iter().position(|state| state.id == active_id) {
		let state = &mut sessions[index];
		state.auto_verify_used = false;
		// A tab is named after the first prompt typed into it, unless it was named when made.
		if tui.workbench_mut().title_from_prompt(active_id, &input) {
			state.title = tui.workbench().active().title.clone();
		}
		let Some(input) = state.prompt_or_queue_for_model_switch(
			input,
			model_switch_pending && active_turn.is_none(),
		) else {
			return Ok(());
		};
		with_session_scope_sync(state.scope.clone(), || {
			session::enqueue_or_start(session::PromptStart {
				prompt: input,
				agent,
				tui: &mut *tui,
				messages: &state.messages,
				verbosity: state.verbosity,
				shell_notes: &mut state.shell_notes,
				composer: &mut state.composer,
				active_turn: &mut active_turn,
				queued_prompts: &mut state.queued_prompts,
				memory: &mut state.memory_preamble,
				front: false,
				mode: state.mode,
			})
		})
	} else {
		Ok(())
	};
	restore_session_turn(turns, active_id, active_scope, &mut active_turn);
	result
}

/// A tab's first prompt goes to the model with the notes earlier sessions left that match it.
pub(super) async fn recall_for_first_prompt(
	input: &str,
	tui: &mut dyn FrontEnd,
	sessions: &mut [session::SessionState],
) -> Result<()> {
	let Some(index) = active_session_index(tui, sessions) else {
		return Ok(());
	};
	if !sessions[index].messages.is_empty() {
		return Ok(());
	}
	sessions[index].memory_preamble = commands::first_prompt_notes(input, tui).await?;
	Ok(())
}

pub(super) fn cancel_active_turn(
	tui: &mut dyn FrontEnd,
	sessions: &mut [session::SessionState],
	turns: &mut Vec<SessionTurn<'_>>,
	session_id: SessionId,
) -> Result<bool> {
	let Some((mut session_turn, scope)) = remove_turn_with_own_scope(turns, session_id) else {
		return Ok(false);
	};
	with_session_scope_sync(scope, || {
		tui.set_output_session(session_id);
		if let Some(state) = sessions.iter_mut().find(|state| state.id == session_id) {
			session_turn
				.turn
				.cancel(tui, &mut state.messages, state.verbosity)?;
			state.queued_prompts.clear();
			conversation::save(state);
		}
		mark_unread_if_background(tui, session_id)?;
		Ok(true)
	})
}

pub(super) fn retry_active_turn(
	tui: &mut dyn FrontEnd,
	turns: &mut [SessionTurn<'_>],
	session_id: SessionId,
) {
	tui.set_output_session(session_id);
	if let Some(session_turn) = turns
		.iter_mut()
		.find(|session_turn| session_turn.session_id == session_id)
		&& session_turn.turn.is_sleeping()
	{
		session_turn.turn.resume_after_backoff();
	}
}

pub(super) fn start_queued_turns<'a>(
	agent: &'a Agent,
	tui: &mut dyn FrontEnd,
	sessions: &mut [session::SessionState],
	turns: &mut Vec<SessionTurn<'a>>,
	model_switch_pending: bool,
) -> Result<()> {
	if model_switch_pending {
		return Ok(());
	}
	for state in sessions.iter_mut() {
		let session_id = state.id;
		if turn_index(turns, session_id).is_some() {
			continue;
		}
		if state.queued_prompts.is_empty() && !state.pending_bg_wakeups.is_empty() {
			events::promote_background_wakeups(
				session_id,
				&mut state.pending_bg_wakeups,
				&mut state.queued_prompts,
				&mut state.announced_bg_wakeups,
			);
		}
		let Some(next_prompt) = state.queued_prompts.pop_front() else {
			continue;
		};
		let scope = state.scope.clone();
		tui.set_output_session(session_id);
		context::enforce_context_watermarks(&mut state.messages, tui)?;
		// What the model reads before the prompt and the screen never shows: the notes earlier
		// sessions left for a tab's first prompt, then the `$` runs since the last turn.
		let turn = with_session_scope_sync(scope.clone(), || {
			ActiveTurn::start(
				agent,
				tui,
				next_prompt,
				format!(
					"{}{}{}",
					Mode::preamble(state.mode),
					state.memory_preamble,
					shell_preamble(&state.shell_notes)
				),
				state.verbosity,
				state.composer.take_attachments(),
				&state.messages,
			)
		})?;
		state.shell_notes.clear();
		state.memory_preamble.clear();
		turns.push(SessionTurn {
			session_id,
			scope,
			turn,
		});
	}
	Ok(())
}
