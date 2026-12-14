//! The way out: refuse what is waiting, stop what was started, say what the session cost.

use std::time::Duration;

use ratatui::text::Line;

use super::super::AgentLoop;
use crate::{conversation, session, swarm_commands};
use refinery_base::Result;
use refinery_tools::approval::set_approval_listener;
use refinery_tui::FrontEnd;

impl AgentLoop {
	/// Close the session: nothing left waiting may be answered, nothing started keeps running,
	/// and the tabs add up to one summary.
	pub(super) async fn finish_session(
		&mut self,
		tui: &mut dyn FrontEnd,
		sessions: &[session::SessionState],
	) -> Result<()> {
		// Anything still waiting is refused on the way out.
		set_approval_listener(false);
		swarm_commands::clear_job_sink();
		let _ = swarm_commands::shutdown_swarm_jobs(Duration::from_secs(2)).await;
		let _ = refinery_swarm::delegate::shutdown_subagents(Duration::from_secs(2)).await;
		let _ = self.registry.shutdown().await;
		// The vision model's server, if this session started one.
		refinery_image::vision::stop().await;
		// What a tab asked to have written on the way out is written, or the wait is given up.
		conversation::flush(sessions, Duration::from_secs(2)).await;

		let message_count = sessions.iter().map(|state| state.messages.len()).sum();
		let session_tokens = sessions.iter().map(|state| state.session_tokens).sum();
		let session_cost = sessions.iter().map(|state| state.session_cost).sum();
		let active_id = tui.workbench().active_id();
		tui.set_output_session(active_id);
		if sessions.len() > 1 {
			tui.commit_system_note(
				"multi-tab accounting",
				vec![Line::from(format!(
					"aggregate totals across {} live tabs",
					sessions.len()
				))],
			)?;
		}
		session::commit_session_summary(tui, message_count, session_tokens, session_cost)?;
		Ok(())
	}
}
