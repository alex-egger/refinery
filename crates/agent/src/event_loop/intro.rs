//! The cards a session opens with: what it runs, what it may call, and what it noticed.

use std::time::Duration;

use ratatui::text::Line;

use super::super::AgentLoop;
use super::model_label;
use refinery_base::{Result, dotenv::Provider};
use refinery_models::{local::LocalServer, models};
use refinery_swarm::{persistence, worktree::workspace_is_git_repo};
use refinery_toolpack::native_count;
use refinery_tui::cards::{body, err, muted};
use refinery_tui::{BannerFacts, FrontEnd};

impl AgentLoop {
	/// Say what this session is: the model, the tools it can call, and the state of the
	/// workspace it landed in.
	pub(super) fn commit_opening_cards(
		&mut self,
		tui: &mut dyn FrontEnd,
		workspace_name: &str,
		boot_elapsed: Duration,
		tool_names: &[String],
	) -> Result<()> {
		// The card counts what this session's model can call, not everything that is mounted.
		let native_active = native_count(tool_names);
		tui.commit_banner(&BannerFacts {
			version: env!("CARGO_PKG_VERSION"),
			workspace: workspace_name,
			model: model_label(&self.active_model),
			provider: &self.env.provider_line(),
			endpoint: &self.env.endpoint_line(),
			native_tool_count: native_active,
			total_tool_count: tool_names.len(),
			mcp_connected: &self.registry.mcp_connected,
			warnings: &self.registry.warnings,
			boot_elapsed,
		})?;
		if self.env.mcp.lazy {
			tui.commit_system_note(
				"mcp is off",
				vec![Line::from(
					"nothing was started; /mcp lists the servers and /mcp on [server|*] starts one",
				)],
			)?;
		}
		// A server the workspace's own configuration brought waits for the user's ok in either
		// MCP mode, and this is where the session asks, with the whole command in the open.
		let held = refinery_mcp::hold::held();
		if !held.is_empty() {
			let mut lines: Vec<Line> = held
				.iter()
				.map(|spec| Line::from(refinery_mcp::hold::question(spec)))
				.collect();
			lines.push(Line::from(
				"nothing from this project's files runs until you say so; /mcp allow * allows every held one",
			));
			tui.commit_system_note("mcp server held", lines)?;
		}
		if self.env.provider == Provider::Local {
			let server = if self
				.local_server
				.as_ref()
				.is_some_and(LocalServer::started_here)
			{
				"started for this session"
			} else {
				"already running"
			};
			let tools = if native_active == 1 {
				"one tool".to_string()
			} else {
				format!("{native_active} tools")
			};
			// A sentence a line, each within the 76 columns an 80-column screen leaves: a line
			// that wraps is cut in two by the mascot, which sits where the live area begins.
			let mut lines = vec![
				Line::from(format!(
					"{} on mistral.rs, {server}",
					models::answering().title
				)),
				Line::from(format!("{tools} · a prompt takes a few seconds")),
			];
			if models::vision_here() {
				lines.push(Line::from(
					"LFM2.5-VL-450M, beside it, reads a picture of the workspace for it",
				));
			} else {
				lines.push(Line::from(
					"it reads no pictures yet: the first one it is asked to read fetches",
				));
				lines.push(Line::from("LFM2.5-VL-450M beside it (902 MB, once)"));
			}
			tui.commit_system_note("local model", lines)?;
		}
		if !workspace_is_git_repo() {
			tui.commit_system_note(
				"no git repository",
				vec![Line::from(
					"convoys, worktrees and the refinery are off here; the file tools work as usual",
				)],
			)?;
		}
		// Nothing the model can call runs on its word, so the first prompt should not surprise.
		tui.commit_system_note(
			"permissions",
			vec![
				Line::from(
					"in this tab every tool asks before it runs: a read, a write, a command, another agent",
				),
				Line::from(
					"y allows it once · a allows that tool for the rest of this run · n or esc refuses it",
				),
				Line::from("/permissions answers up front, for one tool or a whole class"),
			],
		)?;
		// The memory file is off when the configuration says so, and this is the one time it
		// says why. A file that fails to open says so on the first prompt.
		if let Some(reason) = refinery_memory::take_notice() {
			tui.commit_system_note("memory", vec![Line::from(reason)])?;
		}
		// A grant file this start refused is named once, here, where every other note is.
		if let Some(reason) = refinery_tools::permissions::take_notice() {
			tui.commit_system_note("permissions", vec![Line::from(reason)])?;
		}
		if let Some(report) = self.recovery_report.take() {
			let health_error = persistence::health_error();
			if report.degraded.is_some() {
				// The session runs without its convoy state: say why, with the file the
				// failure named, and what is off for the rest of it.
				let mut lines: Vec<Line> = report
					.tui_lines()
					.into_iter()
					.map(|text| Line::from(muted(text)))
					.collect();
				if let Some(error) = health_error {
					lines.push(Line::from(err(format!(
						"[convoy persistence failure: {error}]"
					))));
				}
				tui.commit_system_note("convoy state degraded", lines)?;
			} else if report.is_quiet() && health_error.is_none() {
				tui.commit_note_line(
					"convoy state",
					vec![
						muted(if report.fresh { "fresh" } else { "durable" }),
						muted(" · 0 convoys · "),
						body("/convoy list"),
					],
				)?;
			} else {
				let mut lines: Vec<Line> = report
					.tui_lines()
					.into_iter()
					.map(|text| Line::from(muted(text)))
					.collect();
				if let Some(error) = health_error {
					lines.push(Line::from(err(format!(
						"[convoy persistence failure: {error}]"
					))));
				}
				tui.commit_system_note("convoy state recovery", lines)?;
			}
		}
		Ok(())
	}
}
