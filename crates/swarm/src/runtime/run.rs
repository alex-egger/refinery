//! One unattended Convoy run: start it, wait for it to go quiet, and say how it ended.
//!
//! The Convoy engine advances itself — a worker that finishes drives the next wave and the
//! Refinery from inside its own task — so a run has only three jobs: start the scheduler, stay
//! alive until nothing can move any more, and report what the Convoy came to. It opens no
//! terminal and installs no approval listener; [`refinery_tools::unattended`] says in advance
//! what an unattended worker may run, and a command it does not name is refused.

use std::time::{Duration, Instant};

use serde::Serialize;

use crate::{
	convoy::{Convoy, ConvoyTask, ConvoyTaskStatus, get_convoy, list_escalations},
	delegate::{active_subagent_count, queued_subagent_count},
};
use refinery_base::Error;
use refinery_base::dotenv::Env;
use refinery_base::swarm_config_snapshot;

use super::{
	dispatch::dispatch_ready_wave_automatic, refinery::has_automatic_refinery_candidates,
	scheduler::resume_convoy,
};

/// How long a run waits for its Convoy to go quiet when nothing says otherwise.
pub const DEFAULT_RUN_TIMEOUT_SECS: u64 = 3600;

/// How often a run looks at the Convoy. The engine moves on events, not on this tick; the tick
/// only bounds how long a run takes to notice that nothing is left to move.
const RUN_POLL: Duration = Duration::from_millis(500);

/// What a run waits for, and how patiently.
#[derive(Debug, Clone, Copy)]
pub struct RunOptions {
	/// How long the run waits before it gives up and reports `timeout`.
	pub deadline: Duration,
	/// How often it looks at the Convoy while it waits.
	pub poll: Duration,
}

impl Default for RunOptions {
	fn default() -> Self {
		Self {
			deadline: Duration::from_secs(DEFAULT_RUN_TIMEOUT_SECS),
			poll: RUN_POLL,
		}
	}
}

/// One task as a run reports it.
#[derive(Debug, Serialize)]
pub(crate) struct RunTaskReport {
	pub(crate) id: String,
	pub(crate) role: &'static str,
	pub(crate) status: &'static str,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub(crate) branch: Option<String>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub(crate) commit_sha: Option<String>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub(crate) artifact_summary: Option<String>,
}

impl RunTaskReport {
	fn from_task(task: &ConvoyTask) -> Self {
		Self {
			id: task.id.clone(),
			role: task.role.as_str(),
			status: task.status.as_str(),
			branch: task.branch.clone(),
			commit_sha: task.commit_sha.clone(),
			artifact_summary: task.artifact_summary.clone(),
		}
	}
}

/// How a run ended, and what it left behind.
#[derive(Debug, Serialize)]
pub struct RunReport {
	pub(crate) convoy_id: String,
	/// `completed` and nothing else means every task landed.
	pub status: &'static str,
	pub(crate) tasks: Vec<RunTaskReport>,
	pub(crate) unresolved_escalations: usize,
	/// What starting the scheduler said: the Refinery batch it ran and the wave it dispatched.
	pub(crate) start_report: String,
	pub(crate) elapsed_secs: u64,
	pub(crate) timeout_secs: u64,
}

/// Whether anything can still move this Convoy.
fn is_busy(convoy_id: &str, convoy: &Convoy) -> bool {
	convoy
		.tasks
		.iter()
		.any(|task| task.status == ConvoyTaskStatus::Running)
		|| active_subagent_count() > 0
		|| queued_subagent_count() > 0
		// A candidate the automatic Refinery will take is still work in flight. With the
		// automatic Refinery off nothing will take it, so it is not.
		|| (swarm_config_snapshot().auto_refinery
			&& has_automatic_refinery_candidates(convoy_id))
}

/// How a quiet Convoy ended. The order is what a reader cares about: what went wrong first,
/// then what waits on a person, then what never ran.
pub(crate) fn run_status(convoy: &Convoy) -> &'static str {
	let mut failed = false;
	let mut escalated = false;
	let mut blocked = false;
	let mut awaiting_operator = false;
	let mut awaiting_refinery = false;
	for task in &convoy.tasks {
		match task.status {
			ConvoyTaskStatus::Failed => failed = true,
			ConvoyTaskStatus::Escalated => escalated = true,
			ConvoyTaskStatus::Pending => blocked = true,
			ConvoyTaskStatus::ReadyForRefinery => {
				if task.effective_contract().manual_landing {
					awaiting_operator = true;
				} else {
					awaiting_refinery = true;
				}
			}
			ConvoyTaskStatus::Completed | ConvoyTaskStatus::Running => {}
		}
	}
	if failed {
		return "failed";
	}
	if escalated {
		return "escalated";
	}
	if awaiting_operator {
		return "awaiting_landing_approval";
	}
	if awaiting_refinery {
		return "awaiting_refinery";
	}
	if blocked {
		return "blocked";
	}
	"completed"
}

/// Run `convoy_id` to quiescence and report how it ended.
///
/// Starting a run resumes the Convoy: an operator who paused it asked for the loop to stop,
/// and `--run` is an explicit request to start it again. A Convoy that cannot be found, or
/// that disappears while the run waits, is an error rather than an empty report.
pub fn run_convoy<'a>(
	env: &'a Env,
	convoy_id: &'a str,
	options: RunOptions,
) -> refinery_base::BoxedFuture<'a, Result<RunReport, Error>> {
	std::boxed::Box::pin(run_convoy_chain(env, convoy_id, options))
}

async fn run_convoy_chain(
	env: &Env,
	convoy_id: &str,
	options: RunOptions,
) -> Result<RunReport, Error> {
	if get_convoy(convoy_id).is_none() {
		return Err(format!("unknown convoy `{convoy_id}`").into());
	}
	let started = Instant::now();
	let start_report = resume_convoy(env, convoy_id).await?;
	let mut timed_out = false;
	loop {
		if started.elapsed() >= options.deadline {
			timed_out = true;
			break;
		}
		let Some(convoy) = get_convoy(convoy_id) else {
			return Err(format!("convoy `{convoy_id}` disappeared during the run").into());
		};
		if is_busy(convoy_id, &convoy) {
			tokio::time::sleep(options.poll).await;
			continue;
		}
		// Nothing is running and nothing waits on the Refinery. One more attempt at advancement
		// catches work that became ready without a completion event to drive it; when that
		// leaves the Convoy just as quiet, nothing will move it again and the run is over.
		let _ = dispatch_ready_wave_automatic(env, convoy_id).await?;
		let Some(convoy) = get_convoy(convoy_id) else {
			return Err(format!("convoy `{convoy_id}` disappeared during the run").into());
		};
		if is_busy(convoy_id, &convoy) {
			tokio::time::sleep(options.poll).await;
			continue;
		}
		break;
	}
	let convoy = get_convoy(convoy_id)
		.ok_or_else(|| format!("convoy `{convoy_id}` disappeared during the run"))?;
	Ok(RunReport {
		convoy_id: convoy.id.clone(),
		status: if timed_out {
			"timeout"
		} else {
			run_status(&convoy)
		},
		tasks: convoy.tasks.iter().map(RunTaskReport::from_task).collect(),
		unresolved_escalations: list_escalations(true).len(),
		start_report,
		elapsed_secs: started.elapsed().as_secs(),
		timeout_secs: options.deadline.as_secs(),
	})
}

#[cfg(test)]
mod tests;
