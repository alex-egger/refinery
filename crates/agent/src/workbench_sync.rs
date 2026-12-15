//! Keeping the TUI's workbench tabs and the session state in step.

use std::collections::HashSet;

use ratatui::text::Line;

use refinery_base::Result;
use refinery_tui::{FrontEnd, SessionId, TabFacts, Verbosity, theme::format_tokens};

use super::{session, turns::SessionTurn};

/// Whether a turn that finished in `finished` owes the user a notice: the bell is on, and the
/// tab it finished in is not the one on screen. The unread mark is owed whatever the bell does;
/// this decides only the noise the terminal is given about it.
fn notice_owed(bell: bool, finished: SessionId, on_screen: SessionId) -> bool {
	bell && finished != on_screen
}

/// Count a turn that ended in a tab that is not the one on screen, so its `+n` is the number of
/// turns that finished there since it was last looked at, and ring the bell for it when a notice
/// is owed. What lands while a turn runs (a call asking, a block committed) is not counted: the
/// tab's `▶` says a turn is on.
pub(super) fn mark_unread_if_background(
	tui: &mut dyn FrontEnd,
	session_id: SessionId,
) -> Result<()> {
	let on_screen = tui.workbench().active_id();
	if on_screen != session_id {
		tui.workbench_mut().mark_unread(session_id);
		if notice_owed(tui.bell_enabled(), session_id, on_screen) {
			tui.ring_background_notice(tui.workbench().unread_total())?;
		}
	}
	Ok(())
}

pub(super) fn sync_workbench_sessions(
	tui: &mut dyn FrontEnd,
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
	tui: &mut dyn FrontEnd,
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
		tui.workbench_mut().set_facts(
			state.id,
			TabFacts {
				messages: state.messages.len(),
				tokens: state.session_tokens,
				cost: state.session_cost,
			},
		);
	}
}

pub(super) fn commit_tab_list(tui: &mut dyn FrontEnd) -> Result<()> {
	let active = tui.workbench().active_id();
	let lines = tui
		.workbench()
		.tabs()
		.iter()
		.enumerate()
		.map(|(idx, tab)| {
			let facts = tui.workbench().facts(tab.id);
			let marker = if tab.id == active { "*" } else { " " };
			let mut parts = vec![format!("#{}", tab.id), tab.title.clone()];
			if tab.running {
				parts.push("running".to_string());
			}
			if tui.workbench().is_waiting(tab.id) {
				parts.push("waiting for you".to_string());
			}
			parts.push(format!("{} msgs", facts.messages));
			parts.push(format!("{} tok", format_tokens(facts.tokens)));
			parts.push(format!("${:.5}", facts.cost));
			parts.push(format!("{} queued", tab.queued));
			parts.push(format!(
				"draft {}",
				if tab.has_draft { "yes" } else { "no" }
			));
			if tab.unread > 0 {
				parts.push(format!("{} unread", tab.unread));
			}
			Line::from(format!("{marker} {:>2}. {}", idx + 1, parts.join(" · ")))
		})
		.collect();
	tui.commit_system_note(
		"workbench tabs (F4 picker · F5 jump · /tab switch <id>)",
		lines,
	)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_turn_in_a_tab_that_is_not_on_screen_owes_the_bell() {
		assert!(notice_owed(true, 2, 1));
	}

	#[test]
	fn a_turn_in_the_tab_on_screen_owes_nothing() {
		assert!(!notice_owed(true, 1, 1));
	}

	#[test]
	fn with_the_bell_off_nothing_is_owed() {
		assert!(!notice_owed(false, 2, 1));
	}
}
