//! The turns a session is running, and the scope each one belongs to.

use refinery_tools::session::SessionScope;
use refinery_tui::{FrontEnd, SessionId};

use super::{session, turn::ActiveTurn};

/// One running turn and the scope of the tab that started it. The payload is generic so the
/// scope-attribution logic used by cancellation can be regression-tested with inert turns
/// (no live provider stream required).
pub(super) struct ScopedTurn<T> {
	pub(super) session_id: SessionId,
	pub(super) scope: SessionScope,
	pub(super) turn: T,
}

/// Concrete event-loop turn entry: a scoped turn backed by a streaming provider turn.
pub(super) type SessionTurn<'a> = ScopedTurn<ActiveTurn<'a>>;

pub(super) fn active_session_index(
	tui: &dyn FrontEnd,
	sessions: &[session::SessionState],
) -> Option<usize> {
	let active = tui.workbench().active_id();
	sessions.iter().position(|state| state.id == active)
}

pub(super) fn turn_index<T>(turns: &[ScopedTurn<T>], session_id: SessionId) -> Option<usize> {
	turns
		.iter()
		.position(|session_turn| session_turn.session_id == session_id)
}

/// Remove the turn owned by `session_id` and return it together with **its own** scope.
///
/// The scope must come from the removed entry. Reading `turns[index]` after `Vec::remove`
/// attributes the surviving successor's scope to the cancelled tab, and panics with an
/// out-of-bounds index when the cancelled turn was the only or last one.
pub(super) fn remove_turn_with_own_scope<T>(
	turns: &mut Vec<ScopedTurn<T>>,
	session_id: SessionId,
) -> Option<(ScopedTurn<T>, SessionScope)> {
	let index = turn_index(turns, session_id)?;
	let removed = turns.remove(index);
	let scope = removed.scope.clone();
	Some((removed, scope))
}

pub(super) fn take_session_turn<'a>(
	turns: &mut Vec<SessionTurn<'a>>,
	session_id: SessionId,
) -> Option<ActiveTurn<'a>> {
	turn_index(turns, session_id).map(|index| turns.remove(index).turn)
}

pub(super) fn restore_session_turn<'a>(
	turns: &mut Vec<SessionTurn<'a>>,
	session_id: SessionId,
	scope: Option<SessionScope>,
	turn: &mut Option<ActiveTurn<'a>>,
) {
	if let (Some(turn), Some(scope)) = (turn.take(), scope) {
		turns.push(SessionTurn {
			session_id,
			scope,
			turn,
		});
	}
}

#[cfg(test)]
mod tests;
