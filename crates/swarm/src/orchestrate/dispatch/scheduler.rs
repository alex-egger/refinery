//! Process-local scheduler action handling and JSON/human rendering.

use serde::Serialize;

use crate::{
	convoy::{Convoy, ConvoyTaskStatus, get_convoy, list_convoys},
	runtime::{convoy_supervisor_status, pause_convoy, resume_convoy},
};
use refinery_base::Error;
use refinery_base::dotenv::Env;
use refinery_base::error::Context as _;

use super::super::args::{SwarmOrchestrateArgs, required};

#[derive(Debug, Default, PartialEq, Eq, Serialize)]
pub(super) struct SchedulerTaskCounts {
	pub(super) total: usize,
	pub(super) pending: usize,
	pub(super) running: usize,
	pub(super) ready_for_refinery: usize,
	pub(super) completed: usize,
	pub(super) escalated: usize,
	pub(super) failed: usize,
}

impl SchedulerTaskCounts {
	pub(super) fn from_convoy(convoy: &Convoy) -> Self {
		let mut counts = Self {
			total: convoy.tasks.len(),
			..Self::default()
		};
		for task in &convoy.tasks {
			match task.status {
				ConvoyTaskStatus::Pending => counts.pending += 1,
				ConvoyTaskStatus::Running => counts.running += 1,
				ConvoyTaskStatus::ReadyForRefinery => counts.ready_for_refinery += 1,
				ConvoyTaskStatus::Completed => counts.completed += 1,
				ConvoyTaskStatus::Escalated => counts.escalated += 1,
				ConvoyTaskStatus::Failed => counts.failed += 1,
			}
		}
		counts
	}

	pub(super) fn human_summary(&self) -> String {
		format!(
			"tasks: {} total, {} pending, {} running, {} ready_for_refinery, {} completed, {} escalated, {} failed",
			self.total,
			self.pending,
			self.running,
			self.ready_for_refinery,
			self.completed,
			self.escalated,
			self.failed
		)
	}
}

#[derive(Debug, Serialize)]
pub(super) struct SchedulerConvoyStatus {
	pub(super) convoy_id: String,
	pub(super) state: String,
	pub(super) task_counts: SchedulerTaskCounts,
}

impl SchedulerConvoyStatus {
	pub(super) fn new(convoy: &Convoy) -> Self {
		Self {
			convoy_id: convoy.id.clone(),
			state: convoy_supervisor_status(&convoy.id).as_str().to_string(),
			task_counts: SchedulerTaskCounts::from_convoy(convoy),
		}
	}
}

/// Stable JSON envelope shared by scheduler status and control operations.
#[derive(Debug, Serialize)]
pub(super) struct SchedulerOutput {
	pub(super) action: &'static str,
	pub(super) scheduler_action: String,
	pub(super) scope: &'static str,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub(super) convoy_id: Option<String>,
	pub(super) convoys: Vec<SchedulerConvoyStatus>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub(super) report: Option<String>,
}

impl SchedulerOutput {
	pub(super) fn new(scheduler_action: &str, convoy_id: Option<String>) -> Self {
		Self {
			action: "scheduler",
			scheduler_action: scheduler_action.to_string(),
			scope: "durable",
			convoy_id,
			convoys: Vec::new(),
			report: None,
		}
	}

	pub(super) fn render(self, json_output: bool) -> Result<String, Error> {
		if json_output {
			return serde_json::to_string_pretty(&self)
				.map_err(|error| error.to_string())
				.map_err(Error::from);
		}

		let mut lines = vec![format!(
			"Durable Convoy supervisor {} (pause state survives a harness restart).",
			self.scheduler_action
		)];
		if self.convoys.is_empty() {
			lines.push("No Convoys.".to_string());
		}
		for convoy in &self.convoys {
			lines.push(format!(
				"{} — {}; {}",
				convoy.convoy_id,
				convoy.state,
				convoy.task_counts.human_summary()
			));
		}
		if let Some(report) = self.report {
			lines.push(report);
		}
		Ok(lines.join("\n"))
	}
}

pub(super) fn scheduler_convoy(convoy_id: Option<&str>) -> Result<Convoy, Error> {
	let id = required(convoy_id, "convoy_id")?;
	get_convoy(id)
		.ok_or_else(|| format!("unknown convoy `{id}`"))
		.map_err(Error::from)
}

pub(super) async fn handle_scheduler(args: &SwarmOrchestrateArgs) -> Result<String, Error> {
	handle_scheduler_with_env(args, || Env::new().context("env error")).await
}

pub(super) async fn handle_scheduler_with_env(
	args: &SwarmOrchestrateArgs,
	env: impl FnOnce() -> Result<Env, Error>,
) -> Result<String, Error> {
	// Parse the complete control request before pausing, resuming, or constructing a runtime.
	let scheduler_action = args
		.scheduler_action
		.as_deref()
		.unwrap_or("status")
		.trim()
		.to_ascii_lowercase();
	if !matches!(
		scheduler_action.as_str(),
		"status" | "pause" | "resume" | "start"
	) {
		return Err(format!(
			"unknown scheduler_action `{}`; expected status, pause, resume, or start",
			args.scheduler_action.as_deref().unwrap_or_default()
		)
		.into());
	}

	let json_output = args.json_output.unwrap_or(false);
	if scheduler_action == "status" {
		let (convoy_id, convoys) = match args.convoy_id.as_deref() {
			Some(_) => {
				let convoy = scheduler_convoy(args.convoy_id.as_deref())?;
				(Some(convoy.id.clone()), vec![convoy])
			}
			None => (None, list_convoys()),
		};
		let mut output = SchedulerOutput::new("status", convoy_id);
		output.convoys = convoys.iter().map(SchedulerConvoyStatus::new).collect();
		return output.render(json_output);
	}

	let target = scheduler_convoy(args.convoy_id.as_deref())?;
	let id = target.id.clone();
	let mut output = SchedulerOutput::new(&scheduler_action, Some(id.clone()));
	match scheduler_action.as_str() {
		"pause" => {
			pause_convoy(&id)?;
			output.report = Some(
				"Automatic advancement paused; existing workers and admitted Refinery batches are not cancelled."
					.to_string(),
			);
			output.convoys = vec![SchedulerConvoyStatus::new(&target)];
		}
		"resume" | "start" => {
			let env = env()?;
			let report = resume_convoy(&env, &id).await?;
			// Advancement may have changed task state; re-read the durable snapshot for counts.
			let current = get_convoy(&id).unwrap_or(target);
			output.convoys = vec![SchedulerConvoyStatus::new(&current)];
			output.report = Some(report);
		}
		other => {
			return Err(format!(
				"unknown scheduler_action `{other}`; expected status, pause, resume, or start"
			)
			.into());
		}
	}
	output.render(json_output)
}

#[cfg(test)]
mod tests;
