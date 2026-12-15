//! Routing a background subagent's notification to the tab that owns it.

use refinery_base::Result;
use refinery_tui::FrontEnd;

use super::{events, session, workbench_sync::mark_unread_if_background};

pub(super) fn route_subagent_notification(
	notif: refinery_swarm::delegate::SubagentNotification,
	tui: &mut dyn FrontEnd,
	sessions: &mut [session::SessionState],
) -> Result<()> {
	use refinery_swarm::delegate::SubagentNotification;

	let origin = events::subagent_notification_session(&notif);
	let renders = !matches!(
		&notif,
		SubagentNotification::Progress { .. }
			| SubagentNotification::Queued { .. }
			| SubagentNotification::Started { .. }
	);
	let Some(index) = sessions.iter().position(|state| state.id == origin) else {
		let fallback = sessions
			.iter()
			.position(|state| state.id == session::MAIN_SESSION_ID)
			.unwrap_or(0);
		if let Some(state) = sessions.get(fallback) {
			tui.set_output_session(state.id);
			tui.commit_error(&format!(
				"discarded a late subagent event for closed tab #{origin}"
			))?;
		}
		return Ok(());
	};
	tui.set_output_session(origin);
	let state = &mut sessions[index];
	events::handle_subagent_notification(
		notif,
		tui,
		&mut state.pending_bg_wakeups,
		&mut state.session_cost,
		&mut state.session_tokens,
		&mut state.session_cached_tokens,
	)?;
	if renders {
		mark_unread_if_background(tui, origin)?;
	}
	Ok(())
}
