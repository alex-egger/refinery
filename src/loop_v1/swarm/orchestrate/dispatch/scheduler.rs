//! Process-local scheduler action handling and JSON/human rendering.

use serde::Serialize;

use crate::loop_v1::{
	dotenv::Env,
	swarm::{
		convoy::{Convoy, ConvoyTaskStatus, get_convoy, list_convoys},
		runtime::{convoy_supervisor_status, pause_convoy, resume_convoy},
	},
};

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
			scope: "process-local",
			convoy_id,
			convoys: Vec::new(),
			report: None,
		}
	}

	pub(super) fn render(self, json_output: bool) -> Result<String, String> {
		if json_output {
			return serde_json::to_string_pretty(&self).map_err(|error| error.to_string());
		}

		let mut lines = vec![format!(
			"Process-local Convoy supervisor {} (pause state is not durable).",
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

pub(super) fn scheduler_convoy(convoy_id: Option<&str>) -> Result<Convoy, String> {
	let id = required(convoy_id, "convoy_id")?;
	get_convoy(id).ok_or_else(|| format!("unknown convoy `{id}`"))
}

pub(super) async fn handle_scheduler(args: &SwarmOrchestrateArgs) -> Result<String, String> {
	handle_scheduler_with_env(args, || {
		Env::new().map_err(|error| format!("env error: {error}"))
	})
	.await
}

pub(super) async fn handle_scheduler_with_env(
	args: &SwarmOrchestrateArgs,
	env: impl FnOnce() -> Result<Env, String>,
) -> Result<String, String> {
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
		));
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
			pause_convoy(&id);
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
		_ => unreachable!("scheduler action validated above"),
	}
	output.render(json_output)
}

#[cfg(test)]
mod tests {
	use serde_json::{Value, json};

	use super::super::{args, handle_action, handle_with_health, sample_health};
	use super::*;
	use crate::loop_v1::{
		dotenv::Env,
		swarm::{
			convoy::{
				ConvoyTaskSpec, ConvoyTaskStatus, create_convoy, state::set_test_store_mode,
				try_update_convoy_task,
			},
			runtime::{convoy_supervisor_status, pause_convoy},
		},
	};

	fn scheduler_task(id: &str) -> ConvoyTaskSpec {
		ConvoyTaskSpec {
			id: id.to_string(),
			title: id.to_string(),
			prompt: "scheduler control fixture".to_string(),
			role: None,
			depends_on: Vec::new(),
			touch_paths: Vec::new(),
			acceptance_filter: None,
			model: None,
			max_turns: None,
			contract: None,
			autonomy: None,
			tool_policy: None,
		}
	}

	fn scheduler_fixture(title: &str) -> Convoy {
		set_test_store_mode(false);
		create_convoy(
			title,
			"exercise process-local scheduler controls",
			vec![scheduler_task("pending"), scheduler_task("completed")],
		)
		.expect("scheduler fixture")
	}

	#[tokio::test]
	async fn scheduler_status_defaults_and_pause_reports_scope_and_counts() {
		let convoy = scheduler_fixture("dispatch-scheduler-status-and-pause");
		try_update_convoy_task(&convoy.id, "completed", |task| {
			task.status = ConvoyTaskStatus::Completed;
		})
		.expect("memory fixture update")
		.expect("completed fixture task");

		let paused = handle_action(args(json!({
			"action": "scheduler",
			"scheduler_action": "pause",
			"convoy_id": convoy.id,
			"json_output": true
		})))
		.await
		.expect("pause scheduler");
		let paused: Value = serde_json::from_str(&paused).expect("scheduler JSON object");
		assert!(paused.is_object());
		assert_eq!(paused["action"], "scheduler");
		assert_eq!(paused["scheduler_action"], "pause");
		assert_eq!(paused["scope"], "process-local");
		assert_eq!(paused["convoy_id"], convoy.id);
		assert_eq!(paused["convoys"][0]["state"], "paused");
		assert_eq!(paused["convoys"][0]["task_counts"]["total"], 2);
		assert_eq!(paused["convoys"][0]["task_counts"]["pending"], 1);
		assert_eq!(paused["convoys"][0]["task_counts"]["completed"], 1);

		// Omitted scheduler_action defaults to status, and an omitted ID lists every Convoy.
		let all = handle_action(args(json!({"action": "scheduler", "json_output": true})))
			.await
			.expect("all scheduler status");
		let all: Value = serde_json::from_str(&all).expect("all status JSON");
		assert_eq!(all["scheduler_action"], "status");
		let entry = all["convoys"]
			.as_array()
			.expect("convoy status array")
			.iter()
			.find(|entry| entry["convoy_id"] == convoy.id)
			.expect("fixture in all-Convoy status");
		assert_eq!(entry["state"], "paused");
		assert_eq!(entry["task_counts"]["total"], 2);

		let human = handle_action(args(json!({
			"action": " SCHEDULER ",
			"scheduler_action": " STATUS ",
			"convoy_id": convoy.id
		})))
		.await
		.expect("human scheduler status");
		assert!(human.contains("Process-local"), "{human}");
		assert!(human.contains("paused"), "{human}");
		assert!(human.contains("2 total"), "{human}");
		assert!(human.contains("1 completed"), "{human}");
	}

	#[tokio::test]
	async fn scheduler_validation_precedes_control_side_effects() {
		let convoy = scheduler_fixture("dispatch-scheduler-validation");
		let error = handle_action(args(json!({
			"action": "scheduler",
			"scheduler_action": "bogus",
			"convoy_id": convoy.id,
			"json_output": true
		})))
		.await
		.unwrap_err();
		assert!(error.contains("unknown scheduler_action"), "{error}");
		assert_eq!(
			convoy_supervisor_status(&convoy.id).as_str(),
			"running",
			"invalid operation changed supervisor state"
		);

		for operation in ["pause", "resume", "start"] {
			let error = handle_action(args(json!({
				"action": "scheduler", "scheduler_action": operation, "json_output": true
			})))
			.await
			.unwrap_err();
			assert!(error.contains("convoy_id"), "{operation}: {error}");
		}
		let error = handle_action(args(json!({
			"action": "scheduler", "scheduler_action": "pause", "convoy_id": "missing"
		})))
		.await
		.unwrap_err();
		assert!(error.contains("unknown convoy"), "{error}");
		let error = handle_action(args(json!({
			"action": "scheduler", "convoy_id": "   "
		})))
		.await
		.unwrap_err();
		assert!(error.contains("convoy_id"), "{error}");
	}

	#[tokio::test]
	async fn scheduler_resume_and_start_resume_without_blocking_on_completed_work() {
		let convoy = scheduler_fixture("dispatch-scheduler-resume-and-start");
		for task_id in ["pending", "completed"] {
			try_update_convoy_task(&convoy.id, task_id, |task| {
				task.status = ConvoyTaskStatus::Completed;
			})
			.expect("memory fixture update")
			.expect("completed fixture task");
		}

		for operation in ["resume", "start"] {
			pause_convoy(&convoy.id);
			let output = handle_scheduler_with_env(
				&args(json!({
					"action": "scheduler",
					"scheduler_action": operation,
					"convoy_id": convoy.id,
					"json_output": true
				})),
				|| {
					Ok(Env::from_toml_str(
						"personal = \"sk-test\"\nor_url = \"https://example.test/v1\"",
					)
					.expect("scheduler test env"))
				},
			)
			.await
			.unwrap_or_else(|error| panic!("{operation} failed: {error}"));
			let output: Value = serde_json::from_str(&output).expect("control JSON");
			assert_eq!(output["scheduler_action"], operation);
			assert_eq!(output["scope"], "process-local");
			assert_eq!(output["convoys"][0]["state"], "running");
			assert_eq!(output["convoys"][0]["task_counts"]["completed"], 2);
			assert!(output["report"].as_str().unwrap().contains("running"));
		}
	}

	#[tokio::test]
	async fn scheduler_health_gate_only_rejects_mutating_and_json_requests() {
		let convoy = scheduler_fixture("dispatch-scheduler-health-gate");
		let output = handle_with_health(
			args(json!({"action": "scheduler", "convoy_id": convoy.id})),
			|| sample_health(false, 0, None),
		)
		.await
		.expect("human-readable scheduler status is read-only in memory-only mode");
		assert!(output.contains(&convoy.id));

		for payload in [
			json!({
				"action": "scheduler", "scheduler_action": "pause", "convoy_id": convoy.id
			}),
			json!({"action": "scheduler", "convoy_id": convoy.id, "json_output": true}),
		] {
			let error = handle_with_health(args(payload), || sample_health(false, 0, None))
				.await
				.expect_err("controls and JSON status require durable persistence");
			assert!(error.contains("MEMORY-ONLY"), "{error}");
		}
		assert_eq!(convoy_supervisor_status(&convoy.id).as_str(), "running");
	}
}
