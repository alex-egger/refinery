//! `/decide`: a decision run as a background job — three briefed leaves over the `decide`
//! tool, then `show`, and the report written to `decisions/<slug>.md`. The job's result is
//! delivered through the sink the TUI's loop owns, exactly as a swarm job's is.

use ratatui::text::Line;

use super::super::swarm_jobs::{job_sink, swarm_job_future, track_job_handle};
use refinery_base::Result;
use refinery_decide::{RealLeaves, run_job, slug};
use refinery_memory::{Opened, open, take_notice};
use refinery_tools::session::{SessionScope, spawn_with_session_scope};
use refinery_tui::FrontEnd;
use refinery_tui::cards::{body, dim, err};

/// `/decide <question>` commits one line and starts the run: three leaves in the background,
/// the report under `decisions/`, and the result delivered here when it lands. A bare
/// `/decide` prints the usage.
pub(super) async fn handle_decide_command(tui: &mut dyn FrontEnd, arg: &str) -> Result<()> {
	let question = arg.trim();
	if question.is_empty() {
		return usage(tui);
	}
	// The run weighs its decisions in the memory file, so the file is opened here, before the
	// job starts, the way `/sources` opens it: a run with none says why on a card instead of
	// failing a background job with "the memory file is not open in this run".
	if let Opened::Off(reason) = open().await {
		let _ = take_notice();
		return tui.commit_system_note("decide", off_lines(&reason));
	}
	let title = format!("decide · {}", slug::draft(question));
	tui.commit_system_note("decide", started_lines(question))?;
	match job_sink() {
		Some((session, tx)) => {
			// The job runs under the tab's session scope, so the leaves' tools still ask here,
			// and its result carries the tab's own token and cost.
			let interactive = refinery_tools::workspace::current_interactive_session();
			let scope = SessionScope::capture();
			let owned = question.to_string();
			let job = async move {
				let leaves = RealLeaves;
				run_job(&owned, &leaves).await
			};
			let run = swarm_job_future(title, job, session, interactive, tx);
			let handle = spawn_with_session_scope(scope, run);
			track_job_handle(handle, interactive);
			Ok(())
		}
		None => tui.commit_error(
			"no job sink is running: `/decide` runs its leaves as a background job the TUI's \
			 loop delivers, and this run has none",
		),
	}
}

/// The one line the command commits when a run starts.
fn started_lines(question: &str) -> Vec<Line<'static>> {
	vec![Line::from(body(format!(
		"\"{question}\" is running — decide-draft, decide-challenge and decide-score in the \
			 background; the report lands in decisions/ and the ranking will appear here"
	)))]
}

/// What a bare `/decide` says.
fn usage(tui: &mut dyn FrontEnd) -> Result<()> {
	tui.commit_system_note(
		"decide",
		vec![
			Line::from(body("usage: /decide <question>")),
			Line::from(dim(
				"opens a decision and runs three leaves on it: decide-draft names the options \
				 and the criteria, decide-challenge files the risks and the decision points, \
				 decide-score scores every pair with its reason",
			)),
			Line::from(dim(
				"then the totals are shown and decisions/<slug>.md is written, one report a \
				 decision",
			)),
		],
	)
}

/// The card a run without a memory file gets: the file is off for this run, and this is why.
fn off_lines(reason: &str) -> Vec<Line<'static>> {
	vec![Line::from(err(reason.to_string()))]
}

#[cfg(test)]
mod tests;
