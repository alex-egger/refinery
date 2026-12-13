//! Running the agent for one trial, and keeping the logs it leaves behind.

use std::{path::Path, time::Duration};

use super::{AgentExecution, LabAgentExecutor, write_atomic};
use crate::loop_lab::agent::{AgentRequest, failed_telemetry};
use refinery_base::Error;

/// Run the agent when the trial calls for one. A run that could not start still yields an
/// execution, carrying the failure as telemetry, so that every trial has something to report.
pub(super) fn run(
	request: &AgentRequest,
	repo: &Path,
	timeout: Duration,
	should_run_agent: bool,
	executor: &dyn LabAgentExecutor,
) -> Option<AgentExecution> {
	if !should_run_agent {
		return None;
	}
	Some(match executor.execute(request, repo, timeout) {
		Ok(execution) => execution,
		Err(error) => AgentExecution {
			telemetry: failed_telemetry(request, error.to_string()),
			stdout: String::new(),
			stderr: String::new(),
			exit_code: None,
			timed_out: false,
			logs_truncated: false,
		},
	})
}

/// Write the agent's stdout and stderr under the trial's artifacts, and return the paths to name
/// them by in the report.
pub(super) fn save_logs(
	trial_dir: &Path,
	trial_id: &str,
	execution: &AgentExecution,
) -> Result<(String, String), Error> {
	let stdout = format!("{trial_id}/artifacts/{trial_id}.agent.stdout.log");
	let stderr = format!("{trial_id}/artifacts/{trial_id}.agent.stderr.log");
	write_atomic(
		&trial_dir.join(format!("artifacts/{trial_id}.agent.stdout.log")),
		execution.stdout.as_bytes(),
	)?;
	write_atomic(
		&trial_dir.join(format!("artifacts/{trial_id}.agent.stderr.log")),
		execution.stderr.as_bytes(),
	)?;
	Ok((stdout, stderr))
}
