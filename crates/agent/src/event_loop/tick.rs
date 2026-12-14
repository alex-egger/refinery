//! The frame tick: completion sources, image notes, resync, and what moves on screen.

use std::time::Instant;

use super::state::LoopState;
use crate::{events, session, turns::SessionTurn};
use refinery_base::Result;
use refinery_tools::{session::with_session_scope_sync, workspace::workspace_root};
use refinery_tui::FrontEnd;
use refinery_tui::cards::dim;

/// Everything that happens on the frame clock rather than on an event.
pub(super) fn on_frame_tick(
	tui: &mut dyn FrontEnd,
	sessions: &mut [session::SessionState],
	active_turns: &mut Vec<SessionTurn<'_>>,
	state: &mut LoopState,
) -> Result<()> {
	// `@` and `$ ` in the composer offer the files of the workspace, read over on a
	// thread, and the last commands run.
	let active_id = tui.workbench().active_id();
	let active = sessions.iter().find(|state| state.id == active_id);
	let list_open = active.is_some_and(|state| state.composer.completion_open());
	if let Some(scope) = active.map(|state| state.scope.clone())
		&& (list_open || !state.completion.walked())
	{
		state
			.completion
			.walk_if_stale(with_session_scope_sync(scope, workspace_root));
	}
	if let Some(sources) = state.completion.take_fresh() {
		for session_state in sessions.iter_mut() {
			session_state.composer.set_sources(sources.clone());
		}
		state.dirty = true;
	}
	// An image being drawn says what it is doing: a model being fetched, then
	// the draw.
	for note in refinery_image::take_notes() {
		tui.commit_note_line("image", vec![dim(note)])?;
		state.dirty = true;
	}
	if !state.subagent_stream_open
		&& state.closed_stream_resync.as_mut().is_some_and(|tracker| {
			tracker.poll_resync(
				Instant::now(),
				refinery_swarm::delegate::active_subagent_count(),
				refinery_swarm::delegate::queued_subagent_count(),
			)
		}) {
		for session_state in sessions.iter_mut() {
			events::resync_background_wakeups(
				session_state.id,
				&mut session_state.pending_bg_wakeups,
				&session_state.announced_bg_wakeups,
			);
		}
		state.dirty = true;
	}
	for session_turn in active_turns.iter_mut() {
		session_turn.turn.tick_backoff_countdown();
	}
	if !active_turns.is_empty() {
		tui.step_tick();
		state.dirty = true;
		state.stream_dirty = false;
	} else if state.stream_dirty {
		state.dirty = true;
		state.stream_dirty = false;
	} else if tui.idle_frame_due() {
		// Nothing is streaming: the refinery still moves.
		tui.step_tick();
		state.dirty = true;
	}
	Ok(())
}
