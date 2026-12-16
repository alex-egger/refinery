//! What the runtime tells the terminal about what runs behind it: the swarm's subagents, and
//! the game a tab is waiting on. Given to the terminal once, as the loop is built.

use std::sync::Arc;

use refinery_swarm::delegate;
use refinery_tui::{
	SessionId,
	host::{HostFacts, SubagentRow},
};

/// The runtime's own answer: the swarm's registry and the games' tabs, as they stand.
struct Runtime;

impl HostFacts for Runtime {
	fn subagents_running(&self) -> usize {
		delegate::active_subagent_count()
	}

	fn subagents(&self) -> Vec<SubagentRow> {
		delegate::list_subagent_records()
			.into_iter()
			.map(|record| SubagentRow {
				id: record.id,
				role: record.role,
				model: record.model,
				status: record.status,
				prompt: record.prompt,
				turns_used: record.turns_used,
				elapsed_ms: record.elapsed_ms,
				tokens_used: record.tokens_used,
			})
			.collect()
	}

	fn waiting_in(&self, session: SessionId) -> Option<String> {
		refinery_legacy_matrix_wargame::tabs::hint_for(session)
	}
}

/// Give the terminal its source for what runs behind it. Said once, as the loop is built.
pub(super) fn install() {
	refinery_tui::host::install(Arc::new(Runtime));
}
