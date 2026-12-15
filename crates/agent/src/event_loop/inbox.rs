//! What the loop does when each message it waits for arrives.

use std::time::Instant;

use ratatui::text::Line;
use tokio::sync::{broadcast::error::RecvError, mpsc};

use crate::{
	events, notify::route_subagent_notification, session, swarm_commands,
	workbench_sync::mark_unread_if_background,
};
use refinery_base::Result;
use refinery_legacy_matrix_wargame::tabs::TabNotice;
use refinery_swarm::delegate::SubagentNotification;
use refinery_tools::approval::{ApprovalEvent, pending_approvals};
use refinery_tui::FrontEnd;

use super::state::LoopState;

/// A subagent lifecycle notification, or the stream saying it broke.
pub(super) fn subagent(
	maybe_sub: std::result::Result<SubagentNotification, RecvError>,
	tui: &mut dyn FrontEnd,
	sessions: &mut [session::SessionState],
	state: &mut LoopState,
) -> Result<()> {
	match maybe_sub {
		Ok(notif) => {
			route_subagent_notification(notif, tui, sessions)?;
			state.dirty = true;
		}
		Err(error) => {
			let active_id = tui.workbench().active_id();
			tui.set_output_session(active_id);
			state.subagent_stream_open = events::handle_subagent_stream_error(error, tui)?;
			for session_state in sessions.iter_mut() {
				events::resync_background_wakeups(
					session_state.id,
					&mut session_state.pending_bg_wakeups,
					&session_state.announced_bg_wakeups,
				);
			}
			state.dirty = true;
			if !state.subagent_stream_open {
				state.closed_stream_resync =
					Some(events::ClosedStreamResync::started(Instant::now()));
			}
		}
	}
	Ok(())
}

/// A tool call asking the user before it runs, or the answer to one. A closed or lagging broker
/// leaves the workbench taking the broker's word for what is still pending.
pub(super) fn approval(
	maybe_approval: std::result::Result<ApprovalEvent, RecvError>,
	tui: &mut dyn FrontEnd,
	state: &mut LoopState,
) {
	match maybe_approval {
		Ok(ApprovalEvent::Requested(request)) => {
			tui.workbench_mut().push_approval(request);
		}
		Ok(ApprovalEvent::Resolved {
			request_id,
			session_id,
		}) => {
			tui.workbench_mut().resolve_approval(session_id, request_id);
		}
		// An event went missing: take the broker's word for what is pending.
		Err(RecvError::Lagged(_)) => {
			tui.workbench_mut().sync_approvals(pending_approvals());
		}
		Err(RecvError::Closed) => {
			state.approvals_open = false;
		}
	}
	state.dirty = true;
}

/// A deferred swarm action finished: render it in the tab that spawned it, or say it arrived
/// for a tab that has since closed.
pub(super) fn swarm_job(
	job: swarm_commands::SwarmJobMessage,
	swarm_session: u64,
	tui: &mut dyn FrontEnd,
	sessions: &mut [session::SessionState],
	state: &mut LoopState,
) -> Result<()> {
	let origin = session::origin_session_id(job.interactive_session);
	if job.session == swarm_session {
		if sessions.iter().any(|tab| tab.id == origin) {
			tui.set_output_session(origin);
			let (tokens, cost) = events::handle_swarm_job(tui, job, swarm_session)?;
			if let Some(tab) = sessions.iter_mut().find(|tab| tab.id == origin) {
				tab.record_usage(tokens, cost);
			}
			mark_unread_if_background(tui, origin)?;
		} else {
			let active_id = tui.workbench().active_id();
			tui.set_output_session(active_id);
			tui.commit_error(&format!(
				"discarded a late swarm result for closed tab #{origin}"
			))?;
		}
	}
	swarm_commands::prune_job_handles();
	state.dirty = true;
	Ok(())
}

/// The watch clock. Its first tick only arms it; every later one starts the watches that are
/// due in a task of their own.
pub(super) fn watch_tick(first: &mut bool, watch_tx: &mpsc::UnboundedSender<String>) {
	if *first {
		*first = false;
	} else if let Some(store) = refinery_memory::open_store() {
		// Nothing runs while no memory file is open or no watch exists, and a run that is
		// already going is not started twice.
		let sender = watch_tx.clone();
		tokio::spawn(async move {
			if let Some(card) = refinery_tools::watch::run_due_card(store).await {
				let _ = sender.send(card);
			}
		});
	}
}

/// A watch that ran says what it found, in the tab that is on screen.
pub(super) fn watch_card(card: String, tui: &mut dyn FrontEnd) -> Result<()> {
	tui.set_output_session(tui.workbench().active_id());
	tui.commit_system_note(
		"watch",
		card.lines()
			.map(|line| Line::from(line.to_string()))
			.collect(),
	)?;
	Ok(())
}

/// A tab's game says something: its table, its ask for a ruling, or the white cell standing
/// down. It draws in the tab that plays it.
pub(super) fn game_notice(tui: &mut dyn FrontEnd, notice: TabNotice) -> Result<()> {
	crate::commands::game::render_notice(tui, notice)
}
