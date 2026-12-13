//! The state the interactive loop carries from one iteration to the next.

use super::super::AgentLoop;
use crate::{completion_feed::CompletionFeed, events, session};
use refinery_base::ModelSpec;
use refinery_models::models;
use refinery_tui::SecretPrompt;

/// What the `'session` loop mutates between ticks, gathered so the pieces that act on it take
/// one borrow instead of ten.
pub(super) struct LoopState {
	/// Every tool name the active model can call, sorted.
	pub tool_names: Vec<String>,
	/// A model switch asked for while turns were running, applied once they drain.
	pub pending_model_switch: Option<ModelSpec>,
	/// An MCP server to start or stop, applied once the active turns drain.
	pub pending_mcp: Option<session::McpToggle>,
	/// The prompt taking an API key, while one is being typed. It has the keyboard until it is
	/// answered, and nothing typed into it is shown.
	pub pending_secret: Option<SecretPrompt>,
	/// Whether the agent was built with a vision model beside it, as it was built.
	pub seeing: bool,
	/// The screen needs a full redraw on the next pass.
	pub dirty: bool,
	/// Only what is streaming changed, which the frame tick folds into a redraw.
	pub stream_dirty: bool,
	/// The subagent notification stream is still open; a closed one stops being polled.
	pub subagent_stream_open: bool,
	/// While the subagent stream is closed, how long the loop has been trying to resync it.
	pub closed_stream_resync: Option<events::ClosedStreamResync>,
	/// The approval broker is still open; a closed one stops being polled.
	pub approvals_open: bool,
	/// The `@` and `$ ` sources the composer's completion offers.
	pub completion: CompletionFeed,
}

impl LoopState {
	pub(super) fn new(tool_names: Vec<String>) -> Self {
		Self {
			tool_names,
			pending_model_switch: None,
			pending_mcp: None,
			pending_secret: None,
			seeing: models::vision_here(),
			dirty: true,
			stream_dirty: false,
			subagent_stream_open: true,
			closed_stream_resync: None,
			approvals_open: true,
			completion: CompletionFeed::default(),
		}
	}

	/// The tools a rebuilt agent can call, sorted again.
	pub(super) fn refresh_tool_names(&mut self, agent: &AgentLoop) {
		self.tool_names = agent.registry.active_tool_names(&agent.active_model);
		self.tool_names.sort();
	}
}
