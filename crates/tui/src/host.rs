//! What the terminal shows of the work that runs behind it: the subagents of a swarm, and what
//! a tab is waiting on. The runtime that builds the terminal gives it these once
//! ([`install`]) and the terminal only asks, so nothing in here reaches into the swarm or the
//! games that answer. A terminal that has been told nothing shows no subagents and nothing
//! waiting.

use std::sync::{Arc, OnceLock};

use super::workbench::SessionId;

/// One subagent as a row of the terminal shows it. The swarm keeps a longer record of one; this
/// is the part the screen reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubagentRow {
	pub id: usize,
	pub role: String,
	pub model: String,
	/// `queued`, `running`, or how the run ended.
	pub status: String,
	/// What the subagent was asked, as its row previews the first line.
	pub prompt: String,
	pub turns_used: usize,
	pub elapsed_ms: u64,
	pub tokens_used: u64,
}

/// What runs behind the terminal, as the terminal may ask of it.
pub trait HostFacts: Send + Sync {
	/// How many subagents are running.
	fn subagents_running(&self) -> usize;
	/// Every subagent of this session, oldest first.
	fn subagents(&self) -> Vec<SubagentRow>;
	/// What the status line says in place of its key hints while the tab `session` holds
	/// something that waits on the user, as a game does at a table wanting a ruling. `None` for
	/// a tab with nothing waiting.
	fn waiting_in(&self, session: SessionId) -> Option<String>;
}

static FACTS: OnceLock<Arc<dyn HostFacts>> = OnceLock::new();

/// What a terminal that was told nothing knows.
struct Nothing;

impl HostFacts for Nothing {
	fn subagents_running(&self) -> usize {
		0
	}

	fn subagents(&self) -> Vec<SubagentRow> {
		Vec::new()
	}

	fn waiting_in(&self, _session: SessionId) -> Option<String> {
		None
	}
}

static NOTHING: Nothing = Nothing;

/// The facts as they were given, or none.
fn facts() -> &'static dyn HostFacts {
	FACTS.get().map_or(&NOTHING, |facts| facts.as_ref())
}

/// Tell the terminal where to ask for what runs behind it. Said once, at boot; a second call
/// changes nothing.
pub fn install(facts: Arc<dyn HostFacts>) {
	let _ = FACTS.set(facts);
}

/// How many subagents are running.
pub fn subagents_running() -> usize {
	facts().subagents_running()
}

/// Every subagent of this session, oldest first.
pub fn subagents() -> Vec<SubagentRow> {
	facts().subagents()
}

/// What tab `session` is waiting on, as its status line says it; `None` for nothing.
pub fn waiting_in(session: SessionId) -> Option<String> {
	facts().waiting_in(session)
}

#[cfg(test)]
mod tests;
