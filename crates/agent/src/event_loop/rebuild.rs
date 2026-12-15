//! What the loop rebuilds between turns: a model that moved, an MCP toggle, a skill, a switch.

use ratatui::text::Line;

use super::{super::AgentLoop, state::LoopState};
use crate::{build_with_live_prompt, session};
use refinery_base::Result;
use refinery_tui::FrontEnd;
use refinery_tui::cards::{accent_bold, body};

impl AgentLoop {
	/// Rebuild the agent wherever something it was built with has changed. Called once per
	/// outer iteration, while no turn borrows the agent.
	pub(super) async fn apply_pending_rebuilds(
		&mut self,
		tui: &mut dyn FrontEnd,
		state: &mut LoopState,
	) -> Result<()> {
		// A model may have been put on this machine by a job, or taken off by a command: what
		// the model is offered follows, and the agent is built again where that changed.
		if self.models_moved(&mut state.seeing).await {
			state.refresh_tool_names(self);
			state.dirty = true;
		}
		if let Some(toggle) = state.pending_mcp.take() {
			let (title, working, result) = match toggle {
				session::McpToggle::On(target) => (
					"mcp on",
					Some(format!(
						"connecting {target}; waiting for real tool schemas"
					)),
					self.discover_mcp(&target).await,
				),
				session::McpToggle::Off(target) => {
					("mcp off", None, self.off_mcp(&target).await)
				}
				session::McpToggle::Allow(target) => {
					("mcp allow", None, self.allow_mcp(&target).await)
				}
			};
			if let Some(working) = working {
				tui.commit_system_note(title, vec![Line::from(working)])?;
			}
			match result {
				Ok(summary) => tui.commit_system_note(title, vec![Line::from(summary)])?,
				Err(error) => tui.commit_error(&format!("{title} failed: {error}"))?,
			}
			state.refresh_tool_names(self);
			state.dirty = true;
		}

		// A skill was loaded while a turn ran. Once no turn is active the agent is built again,
		// and the skill is in the instructions from then on.
		if refinery_skills::take_rebuild_request() {
			self.agent = build_with_live_prompt(&self.env, &self.active_model, &self.registry);
			state.dirty = true;
		}

		// A `swarm_orchestrate(action: 'config')` changed the mode while a turn ran. Once no
		// turn is active the agent is built again, so the Mayor contract arrives (or leaves)
		// the preamble at the switch itself.
		if refinery_swarm::take_agent_rebuild_request() {
			self.agent = build_with_live_prompt(&self.env, &self.active_model, &self.registry);
			state.dirty = true;
		}

		if let Some(new_model) = state.pending_model_switch.take() {
			// The previous iteration's SessionTurn vector is empty and dropped before this
			// mutable rebuild. No stream can retain a borrow of the old agent.
			self.agent = build_with_live_prompt(&self.env, &new_model, &self.registry);
			self.active_model = new_model.clone();
			state.refresh_tool_names(self);
			let active_id = tui.workbench().active_id();
			tui.set_output_session(active_id);
			tui.commit_system_note(
				"model updated",
				vec![Line::from(vec![
					body("switched active model to "),
					accent_bold(new_model.to_string()),
				])],
			)?;
			state.dirty = true;
		}
		Ok(())
	}
}
