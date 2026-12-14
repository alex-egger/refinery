//! Polling the running turns and handling what comes back from a stream.

use futures::future::select_all;

use refinery_base::Result;
use refinery_tools::session::{with_session_scope, with_session_scope_sync};
use refinery_tui::{FrontEnd, SessionId};

use super::{
	conversation, session,
	turn::{OwnShellOutcome, StreamErrorDisposition, TurnPollEvent, poll_active_turn},
	turns::SessionTurn,
	verification,
	workbench_sync::mark_unread_if_background,
};

/// Poll every turn without awaiting any one stream to completion. Task-local attribution wraps
/// the actual stream/backoff poll, so rig tools and all nested spawns inherit the owning tab.
pub(super) async fn poll_session_turns(
	turns: &mut Vec<SessionTurn<'_>>,
) -> (usize, SessionId, TurnPollEvent) {
	let polls: Vec<_> = turns
		.iter_mut()
		.enumerate()
		.map(|(index, session_turn)| {
			let session_id = session_turn.session_id;
			Box::pin(with_session_scope(session_turn.scope.clone(), async move {
				(
					index,
					session_id,
					poll_active_turn(&mut session_turn.turn).await,
				)
			}))
		})
		.collect();
	let (ready, _, _) = select_all(polls).await;
	ready
}

pub(super) fn handle_turn_poll(
	index: usize,
	event: TurnPollEvent,
	tui: &mut dyn FrontEnd,
	sessions: &mut [session::SessionState],
	turns: &mut Vec<SessionTurn<'_>>,
	dirty: &mut bool,
	stream_dirty: &mut bool,
) -> Result<()> {
	let Some(scope) = turns.get(index).map(|turn| turn.scope.clone()) else {
		return Ok(());
	};
	with_session_scope_sync(scope, || {
		handle_turn_poll_scoped(index, event, tui, sessions, turns, dirty, stream_dirty)
	})
}

fn handle_turn_poll_scoped(
	index: usize,
	event: TurnPollEvent,
	tui: &mut dyn FrontEnd,
	sessions: &mut [session::SessionState],
	turns: &mut Vec<SessionTurn<'_>>,
	dirty: &mut bool,
	stream_dirty: &mut bool,
) -> Result<()> {
	let Some(session_id) = turns.get(index).map(|session_turn| session_turn.session_id) else {
		return Ok(());
	};
	let Some(session_index) = sessions.iter().position(|state| state.id == session_id) else {
		return Ok(());
	};
	tui.set_output_session(session_id);
	match event {
		TurnPollEvent::BackoffElapsed => {
			turns[index].turn.resume_after_backoff();
			*dirty = true;
		}
		TurnPollEvent::OwnShellDone => {
			let state = &mut sessions[session_index];
			match turns[index].turn.finish_own_shell(tui, state.verbosity)? {
				OwnShellOutcome::Continue => *dirty = true,
				OwnShellOutcome::Done { run, images } => {
					turns.remove(index);
					if !run.is_empty() {
						state.shell_notes.push(run);
						// The last few runs are enough for the model to know about.
						if state.shell_notes.len() > 3 {
							let stale = state.shell_notes.len() - 3;
							state.shell_notes.drain(..stale);
						}
					}
					// Nothing was asked of the model, so the images go back to the draft.
					for image in images {
						state.composer.attach(image);
					}
					*dirty = true;
					*stream_dirty = false;
				}
			}
		}
		TurnPollEvent::StreamStalled => {
			*dirty = true;
			*stream_dirty = false;
			let disposition = turns[index].turn.handle_stream_error(
				"LLM stream stalled with no response bytes received for 90s",
				tui,
				sessions[session_index].verbosity,
			)?;
			if let StreamErrorDisposition::Fatal(formatted) = disposition {
				let session_turn = turns.remove(index);
				session_turn.turn.abort_with_formatted_error(
					tui,
					&mut sessions[session_index].messages,
					&formatted,
				)?;
				conversation::save(&sessions[session_index]);
				mark_unread_if_background(tui, session_id)?;
			}
		}
		TurnPollEvent::Stream(stream_item) => match stream_item {
			Some(Ok(item)) => {
				let state = &mut sessions[session_index];
				let committed = turns[index].turn.handle_stream_item(
					item,
					tui,
					state.verbosity,
					&mut state.session_cost,
					&mut state.session_tokens,
					&mut state.session_cached_tokens,
				)?;
				if committed {
					*dirty = true;
					*stream_dirty = false;
				} else {
					*stream_dirty = true;
				}
			}
			Some(Err(err)) => {
				*dirty = true;
				*stream_dirty = false;
				let disposition = turns[index].turn.handle_stream_error(
					&err.to_string(),
					tui,
					sessions[session_index].verbosity,
				)?;
				if let StreamErrorDisposition::Fatal(formatted) = disposition {
					let session_turn = turns.remove(index);
					session_turn.turn.abort_with_formatted_error(
						tui,
						&mut sessions[session_index].messages,
						&formatted,
					)?;
					conversation::save(&sessions[session_index]);
					mark_unread_if_background(tui, session_id)?;
				}
			}
			None => {
				*dirty = true;
				*stream_dirty = false;
				let mut session_turn = turns.remove(index);
				let state = &mut sessions[session_index];
				session_turn
					.turn
					.finish(tui, &mut state.messages, state.verbosity)?;
				conversation::save(state);
				verification::maybe_enqueue_verification_gate(
					tui,
					&mut state.queued_prompts,
					&mut state.auto_verify_used,
				)?;
				mark_unread_if_background(tui, session_id)?;
			}
		},
	}
	Ok(())
}
