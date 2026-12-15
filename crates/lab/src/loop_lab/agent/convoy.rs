//! The convoy candidate: one lead task carries the goal, the engine delegates the rest.
//!
//! Runs inside the trial's `lab-agent` subprocess, whose working directory is the fixture copy,
//! so the Convoy's `convoys.json` lands in that copy's `.git/loop/` and never in the host
//! repository. The trial's telemetry is the convoy's whole: every subagent record the run
//! created, summed, so the parent's judging, comparator and cost gate keep working unchanged.

use std::time::Duration;

use refinery_base::dotenv::Env;
use refinery_base::update_swarm_config;
use refinery_swarm::convoy::{ConvoyTaskSpec, create_convoy, get_convoy, list_escalations};
use refinery_swarm::delegate::list_subagent_records;
use refinery_swarm::runtime::{RunOptions, RunReport, run_convoy};
use refinery_tools::unattended::{ShellGrant, UnattendedPolicy, install_unattended_policy};

use super::{AgentRequest, AgentTelemetry, CandidateTopology, failed_telemetry};

/// The trial task that carries the goal, and the title and goal the Convoy is created under.
/// The engine derives every other task from what the lead delegates, so a convoy trial has
/// exactly one pre-declared task.
const TRIAL_TASK_ID: &str = "trial-goal";

/// Run the request as a convoy in the current fixture workspace and report its whole telemetry.
pub(super) async fn execute_convoy_request(request: AgentRequest) -> AgentTelemetry {
	let Some(topology) = &request.topology else {
		// The dispatcher only sends requests with a topology here, but a wrong dispatch must
		// stay loud rather than turn into a single worker wearing a convoy's name.
		return failed_telemetry(&request, "convoy dispatch without a topology".to_string());
	};
	if let Err(error) = apply_topology(&request, topology) {
		return failed_telemetry(&request, error);
	}
	// The Refinery lands a worker's branch with `cargo`, and landing itself moves `git` state;
	// an unattended run installs its grants in advance or every such command is refused.
	install_unattended_policy(UnattendedPolicy::new(vec![ShellGrant {
		role: None,
		commands: vec!["cargo *".to_string(), "git *".to_string()],
	}]));
	let env = match Env::new() {
		Ok(env) => env,
		Err(error) => return failed_telemetry(&request, error.to_string()),
	};
	let spec = ConvoyTaskSpec {
		id: TRIAL_TASK_ID.to_string(),
		title: TRIAL_TASK_ID.to_string(),
		prompt: request.prompt.clone(),
		role: Some(topology.lead_role.clone()),
		depends_on: Vec::new(),
		touch_paths: request.allowed_paths.clone(),
		acceptance_filter: None,
		model: Some(request.model.clone()),
		max_turns: Some(request.max_turns),
		contract: None,
		autonomy: None,
		tool_policy: None,
	};
	let convoy = match create_convoy(TRIAL_TASK_ID, &request.prompt, vec![spec]) {
		Ok(convoy) => convoy,
		Err(error) => return failed_telemetry(&request, error.to_string()),
	};
	// Stop a little before the parent's process-group kill at the same number of seconds, so a
	// convoy that runs out of time still reports what it did instead of dying mid-write.
	let deadline = if request.timeout_secs > 0 {
		Duration::from_secs(request.timeout_secs.saturating_sub(5).max(1))
	} else {
		RunOptions::default().deadline
	};
	let report = match run_convoy(
		&env,
		&convoy.id,
		RunOptions {
			deadline,
			..RunOptions::default()
		},
	)
	.await
	{
		Ok(report) => report,
		Err(error) => return failed_telemetry(&request, error.to_string()),
	};
	telemetry_from_run(&request, &convoy.id, &report)
}

/// Point the run at the candidate's role classes: the lead model and worker model, and how deep
/// delegation may go. Everything else keeps the workspace's configuration.
fn apply_topology(request: &AgentRequest, topology: &CandidateTopology) -> Result<(), String> {
	let lead_model = request
		.model
		.parse()
		.map_err(|error| format!("topology lead model: {error}"))?;
	let worker_model = topology
		.worker_model
		.parse()
		.map_err(|error| format!("topology worker model: {error}"))?;
	update_swarm_config(|config| {
		config.lead_model = lead_model;
		config.worker_model = worker_model;
		config.max_depth = topology.depth;
	});
	Ok(())
}

/// One telemetry value for the whole run: the sum of the workers it created, judged by how the
/// run ended. Only every task landed counts as completed; anything else is a failed trial with
/// the run's own ending named in the error. The convoy's id comes from its creation, since the
/// run report's own fields past the status are crate-private.
fn telemetry_from_run(
	request: &AgentRequest,
	convoy_id: &str,
	report: &RunReport,
) -> AgentTelemetry {
	// The child is a fresh process, so every record it holds is one this run created.
	let records = list_subagent_records();
	// The run report's own task list is crate-private, so the convoy's durable state is the
	// per-task evidence: it holds the same tasks the run just finished driving.
	let tasks = get_convoy(convoy_id)
		.map(|convoy| {
			convoy
				.tasks
				.iter()
				.map(|task| format!("{}={}", task.id, task.status.as_str()))
				.collect::<Vec<_>>()
		})
		.unwrap_or_default();
	let unresolved_escalations = list_escalations(true).len();
	let completed = report.status == "completed" && !records.is_empty();
	let turns_used: usize = records.iter().map(|record| record.turns_used).sum();
	let tokens_used: u64 = records.iter().map(|record| record.tokens_used).sum();
	let cost_usd: f64 = records.iter().map(|record| record.cost_usd).sum();
	let cost_reported =
		!records.is_empty() && records.iter().all(|record| record.cost_reported);
	let retries: u32 = records.iter().map(|record| record.retries).sum();
	let elapsed_ms = records
		.iter()
		.map(|record| record.elapsed_ms)
		.max()
		.unwrap_or(0);
	let exhausted: Vec<String> = records
		.iter()
		.filter_map(|record| record.budget_exhausted.clone())
		.collect();
	let budget_exhausted = if exhausted.is_empty() {
		None
	} else {
		Some(exhausted.join("; ").chars().take(400).collect())
	};
	let mut error: Option<String> = if completed {
		None
	} else {
		Some(
			format!(
				"convoy run ended `{}` with {unresolved_escalations} unresolved escalation(s){})",
				report.status,
				if tasks.is_empty() {
					String::new()
				} else {
					format!(", tasks {}", tasks.join(", "))
				},
			)
			.chars()
			.take(400)
			.collect(),
		)
	};
	if let Some(record) = records.iter().find_map(|record| record.error.clone()) {
		// A worker's own last error says more than a status word; keep it after the ending.
		if let Some(error) = &mut error {
			error.push_str("; ");
			error.push_str(&record.chars().take(200).collect::<String>());
		}
	}
	AgentTelemetry {
		status: if completed { "completed" } else { "failed" }.to_string(),
		model: request.model.clone(),
		output: format!(
			"convoy `{convoy_id}`: {} task(s){}",
			tasks.len(),
			if tasks.is_empty() {
				String::new()
			} else {
				format!(": {}", tasks.join(", "))
			}
		),
		error,
		turns_used,
		max_turns: request.max_turns,
		tokens_used,
		prompt_tokens: None,
		completion_tokens: None,
		cached_tokens: 0,
		cost_usd,
		cost_reported,
		retries,
		budget_exhausted,
		structured_status: completed.then(|| "complete".to_string()),
		stop_reason: Some(report.status.to_string()),
		elapsed_ms,
	}
}
