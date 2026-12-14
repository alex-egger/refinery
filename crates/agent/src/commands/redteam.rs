//! `/redteam`: the command that starts the work, and the background job that writes the
//! report and lands its card through the session's job sink.

use ratatui::text::Line;

use super::super::swarm_jobs::{job_sink, swarm_job_future, track_job_handle};
use refinery_base::Error;
use refinery_base::error::Context as _;
use refinery_base::{Result, dotenv::Env};
use refinery_redteam::{RealLeaves, resolve_target, run_redteam, start_line};
use refinery_tools::{
	session::{SessionScope, spawn_with_session_scope},
	workspace::{atomic_write_file, current_interactive_session, workspace_root},
};
use refinery_tui::FrontEnd;
use refinery_tui::cards::body;

/// `/redteam <file | text>`: a file of the workspace or the text as given, attacked by four
/// briefed leaves, one stance each, and ranked by a synthesis into `redteam/<slug>.md`. The
/// work runs as a background job under the tab's session scope; its card lands when it is
/// done, with the report's path and the ranked claims.
pub(super) fn handle_redteam_command(tui: &mut dyn FrontEnd, arg: &str) -> Result<()> {
	let target = match resolve_target(arg) {
		Ok(target) => target,
		Err(message) => return tui.commit_error(&message.to_string()),
	};
	let (session, tx) = match job_sink() {
		Some(pair) => pair,
		None => {
			return tui.commit_error(
				"the red team runs as a background job, and this session has no job sink",
			);
		}
	};
	let env = match Env::new() {
		Ok(env) => env,
		Err(error) => {
			return tui.commit_error(&format!(
				"the red team needs a model to argue with: {error}"
			));
		}
	};
	tui.commit_system_note(
		"red team",
		vec![Line::from(body(start_line(target.name(), target.slug())))],
	)?;

	let name = target.name().to_string();
	let interactive_session = current_interactive_session();
	let scope = SessionScope::capture();
	let job = async move {
		let outcome = run_redteam(&target, RealLeaves { env }).await?;
		let path = workspace_root()
			.join("redteam")
			.join(format!("{}.md", target.slug()));
		atomic_write_file(&path, outcome.markdown.as_bytes())
			.context("the report could not be written")?;
		Ok::<String, Error>(outcome.output)
	};
	let run = swarm_job_future(
		format!("red team {name}"),
		job,
		session,
		interactive_session,
		tx,
	);
	let handle = spawn_with_session_scope(scope, run);
	track_job_handle(handle, interactive_session);
	Ok(())
}
