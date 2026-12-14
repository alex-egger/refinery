//! Drawing the active session's frame.

use refinery_base::Result;
use refinery_catalog::workspace_unverified_count;
use refinery_tools::session::with_session_scope_sync;
use refinery_tui::{FrontEnd, StatusSnapshot};

use super::{
	session,
	turns::{SessionTurn, active_session_index},
};

pub(super) fn draw_active_session(
	tui: &mut dyn FrontEnd,
	sessions: &[session::SessionState],
	turns: &[SessionTurn<'_>],
	workspace_name: &str,
	active_model: &str,
	tool_count: usize,
) -> Result<()> {
	let Some(index) = active_session_index(tui, sessions) else {
		return Ok(());
	};
	let active_id = sessions[index].id;
	let state = &sessions[index];
	with_session_scope_sync(state.scope.clone(), || {
		let queued_vec: Vec<String> = state.queued_prompts.iter().cloned().collect();
		let snapshot = StatusSnapshot {
			workspace: workspace_name,
			model: active_model,
			tool_count,
			message_count: state.messages.len(),
			verbosity: state.verbosity,
			session_cost: state.session_cost,
			max_session_cost_usd: state.scope.budget.snapshot().max_session_cost_usd,
			session_unpriced: state.scope.budget.session_unpriced_requests(),
			session_tokens: state.session_tokens,
			session_cached_tokens: state.session_cached_tokens,
			queued_prompts: state.queued_prompts.len(),
			queued_items: &queued_vec,
			// These three counters intentionally remain process-global; the ops drawer labels
			// them "global swarm". Turn, draft, queue, history and spend above are tab-local.
			active_subagents: refinery_swarm::delegate::active_subagent_count(),
			queued_subagents: refinery_swarm::delegate::queued_subagent_count(),
			completed_subagents: refinery_swarm::delegate::completed_subagent_count(),
			unverified_files: workspace_unverified_count(),
			turn: turns
				.iter()
				.find(|session_turn| session_turn.session_id == active_id)
				.map(|session_turn| &session_turn.turn.ui),
		};
		tui.set_output_session(active_id);
		let compaction = refinery_compaction::GLOBAL_COMPACTION.snapshot();
		tui.set_context(
			&state.messages,
			compaction
				.auto_enabled
				.then_some(compaction.auto_compact_tokens),
		);
		tui.draw(&state.composer, &snapshot)
	})
}
