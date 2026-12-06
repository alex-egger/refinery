//! Keeping the TUI's workbench tabs and the session state in step.

use std::collections::HashSet;

use ratatui::text::Line;

use crate::{
	Result,
	loop_v1::tui::{InlineTui, SessionId, Verbosity},
};

use super::{session, turns::SessionTurn};

/// Count a turn that ended in a tab that is not the one on screen, so its `+n` is the number of
/// turns that finished there since it was last looked at. What lands while a turn runs (a call
/// asking, a block committed) is not counted: the tab's `▶` says a turn is on.
pub(super) fn mark_unread_if_background(tui: &mut InlineTui, session_id: SessionId) {
	if tui.workbench().active_id() != session_id {
		tui.workbench_mut().mark_unread(session_id);
	}
}

pub(super) fn sync_workbench_sessions(
	tui: &mut InlineTui,
	sessions: &mut Vec<session::SessionState>,
	inherited_verbosity: Verbosity,
) {
	let tabs: Vec<(SessionId, String)> = tui
		.workbench()
		.tabs()
		.iter()
		.map(|tab| (tab.id, tab.title.clone()))
		.collect();
	for (id, title) in tabs {
		if let Some(state) = sessions.iter_mut().find(|state| state.id == id) {
			state.title = title;
		} else {
			sessions.push(session::SessionState::new(id, title, inherited_verbosity));
			tui.ensure_output_session(id);
		}
	}
}

pub(super) fn sync_tab_metadata(
	tui: &mut InlineTui,
	sessions: &[session::SessionState],
	turns: &[SessionTurn<'_>],
) {
	let running: HashSet<SessionId> = turns
		.iter()
		.map(|session_turn| session_turn.session_id)
		.collect();
	for state in sessions {
		tui.workbench_mut()
			.set_running(state.id, running.contains(&state.id));
		tui.workbench_mut()
			.set_queued(state.id, state.queued_prompts.len());
		tui.workbench_mut()
			.set_draft(state.id, !state.composer.is_empty());
	}
}

pub(super) fn commit_tab_list(tui: &mut InlineTui) -> Result<()> {
	let active = tui.workbench().active_id();
	let lines = tui
		.workbench()
		.tabs()
		.iter()
		.map(|tab| {
			let marker = if tab.id == active { "*" } else { " " };
			let running = if tab.running { " running" } else { "" };
			let unread = if tab.unread > 0 {
				format!(" · {} unread", tab.unread)
			} else {
				String::new()
			};
			Line::from(format!(
				"{marker} #{} {}{} · {} queued · draft {}{unread}",
				tab.id,
				tab.title,
				running,
				tab.queued,
				if tab.has_draft { "yes" } else { "no" },
			))
		})
		.collect();
	tui.commit_system_note("workbench tabs (/tab switch <id>)", lines)
}
