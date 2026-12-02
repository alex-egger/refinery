//! Structured subagent escalations and Mayor/Lead resolutions.
//!
//! Task-changing escalations are generation-fenced: only a caller holding the current
//! convoy/task/attempt (and, for worker callbacks, the current subagent ID) may mutate task state.
//! In durable mode the escalation and task change are persisted as one atomic snapshot write.

use crate::loop_v1::swarm::persistence::ConvoyStore;

use super::{
	ConvoyAssignment, EscalationRecord,
	state::{fenced_task_mut, next_escalation_id, read_store, unix_now, write_store},
	types::{ConvoyTaskHistory, ConvoyTaskStatus, ConvoyUpdateRejected},
};

struct EscalationInput {
	subagent_id: Option<usize>,
	convoy_id: Option<String>,
	convoy_task_id: Option<String>,
	branch: Option<String>,
	summary: String,
	details: String,
	options: Vec<String>,
}

fn build_record(
	store: &mut ConvoyStore,
	attempt: u64,
	input: EscalationInput,
) -> EscalationRecord {
	EscalationRecord {
		id: next_escalation_id(store),
		attempt,
		subagent_id: input.subagent_id,
		convoy_id: input.convoy_id,
		convoy_task_id: input.convoy_task_id,
		branch: input.branch,
		summary: input.summary,
		details: input.details,
		options: input.options,
		resolved: false,
		resolution: None,
		created_at_secs: unix_now(),
	}
}

/// Fallible recording used by orchestration paths that can propagate durability errors.
fn try_record_escalation(
	subagent_id: Option<usize>,
	convoy_id: Option<String>,
	convoy_task_id: Option<String>,
	branch: Option<String>,
	summary: String,
	details: String,
	options: Vec<String>,
) -> Result<EscalationRecord, String> {
	let mut guard = write_store();
	guard.mutate(move |store| {
		let mut attempt = 0;
		if let (Some(worker), Some(cid), Some(tid)) =
			(&subagent_id, &convoy_id, &convoy_task_id)
			&& let Some(convoy) = store.convoys.iter_mut().find(|c| &c.id == cid)
			&& let Some(task) = convoy.tasks.iter_mut().find(|t| &t.id == tid)
			&& task.subagent_id == Some(*worker)
		{
			// The legacy `escalate_blocker` path carries no generation, so bind the
			// record to the generation it actually halted.
			task.status = ConvoyTaskStatus::Escalated;
			attempt = task.attempt;
		}
		let record = build_record(
			store,
			attempt,
			EscalationInput {
				subagent_id,
				convoy_id,
				convoy_task_id,
				branch,
				summary,
				details,
				options,
			},
		);
		store.escalations.push(record.clone());
		record
	})
}

/// Record a structured blocker escalation and mark the associated Convoy task (if any) as `Escalated`.
///
/// This compatibility entry point is used by `escalate_blocker`, which carries a subagent ID but
/// no generation. The task is only flipped when that subagent is still the task's current worker;
/// an orphaned record may still be surfaced to the Mayor, but it cannot change task state.
///
/// On a persistence failure nothing is recorded in durable state; the returned record carries a
/// zero ID and a warning summary, and the failure is exposed via `swarm_orchestrate(action:"health")`.
pub fn record_escalation(
	subagent_id: Option<usize>,
	convoy_id: Option<String>,
	convoy_task_id: Option<String>,
	branch: Option<String>,
	summary: String,
	details: String,
	options: Vec<String>,
) -> EscalationRecord {
	match try_record_escalation(
		subagent_id,
		convoy_id.clone(),
		convoy_task_id.clone(),
		branch.clone(),
		summary.clone(),
		details.clone(),
		options.clone(),
	) {
		Ok(record) => record,
		Err(error) => EscalationRecord {
			id: 0,
			attempt: 0,
			subagent_id,
			convoy_id,
			convoy_task_id,
			branch: None,
			summary: format!("[NOT PERSISTED: {error}] {summary}"),
			details: "Convoy snapshot write failed; no escalation was durably recorded."
				.to_string(),
			options: vec![
				"Check `swarm_orchestrate(action:\"health\")` before retrying.".to_string(),
			],
			resolved: false,
			resolution: None,
			created_at_secs: unix_now(),
		},
	}
}

/// Generation-(and optionally worker-)checked escalation used by lifecycle callbacks.
///
/// Returns [`ConvoyUpdateRejected`] without recording anything or touching task state when the
/// generation or worker no longer matches the current assignment.
// Cohesive descriptor for one generation-fenced escalation; kept positional to preserve the
// facade used by lifecycle callbacks.
#[allow(clippy::too_many_arguments)]
pub fn record_escalation_checked(
	subagent_id: Option<usize>,
	convoy_id: Option<String>,
	convoy_task_id: Option<String>,
	attempt: u64,
	branch: Option<String>,
	summary: String,
	details: String,
	options: Vec<String>,
) -> Result<EscalationRecord, ConvoyUpdateRejected> {
	let (Some(cid), Some(tid)) = (convoy_id.clone(), convoy_task_id.clone()) else {
		return Err(ConvoyUpdateRejected::MissingTask);
	};
	let mut guard = write_store();
	guard
		.mutate(move |store| {
			let task = fenced_task_mut(store, &cid, &tid, attempt, subagent_id)?;
			task.status = ConvoyTaskStatus::Escalated;
			let record = build_record(
				store,
				attempt,
				EscalationInput {
					subagent_id,
					convoy_id: Some(cid.clone()),
					convoy_task_id: Some(tid.clone()),
					branch,
					summary,
					details,
					options,
				},
			);
			store.escalations.push(record.clone());
			Ok::<_, ConvoyUpdateRejected>(record)
		})
		.map_err(ConvoyUpdateRejected::PersistenceFailed)?
}

/// Checked escalation for a dispatched worker that carries its assignment generation.
pub fn record_assignment_escalation(
	assignment: &ConvoyAssignment,
	subagent_id: usize,
	branch: Option<String>,
	summary: String,
	details: String,
	options: Vec<String>,
) -> Result<EscalationRecord, ConvoyUpdateRejected> {
	record_escalation_checked(
		Some(subagent_id),
		Some(assignment.convoy_id.clone()),
		Some(assignment.task_id.clone()),
		assignment.attempt,
		branch,
		summary,
		details,
		options,
	)
}

pub fn list_escalations(unresolved_only: bool) -> Vec<EscalationRecord> {
	read_store()
		.escalations
		.iter()
		.filter(|e| !unresolved_only || !e.resolved)
		.cloned()
		.collect()
}

/// Resolve an escalation and optionally re-queue its associated Convoy task with the resolution
/// directive appended.
///
/// Re-queueing advances the task generation and clears launch/result fields from the old branch,
/// while retaining its branch/worktree identity in the prompt and task history for inspection.
/// A record can only be resolved once: stale or already-resolved resolutions are rejected before
/// any mutation, so a refused resolve cannot leave a half-applied escalation/task state.
pub fn resolve_escalation(
	escalation_id: usize,
	resolution: &str,
	requeue_task: bool,
) -> Result<EscalationRecord, String> {
	let resolution = resolution.trim().to_string();
	let mut guard = write_store();
	guard
		.mutate(move |store| {
			let idx = store
				.escalations
				.iter()
				.position(|e| e.id == escalation_id)
				.ok_or_else(|| format!("unknown escalation #{escalation_id}"))?;
			let record = &store.escalations[idx];
			if record.resolved {
				return Err(format!("escalation #{escalation_id} is already resolved"));
			}
			let recorded_attempt = record.attempt;
			let convoy_id = record.convoy_id.clone();
			let task_id = record.convoy_task_id.clone();

			// Validate the requeue target before consuming the escalation. A stale resolution
			// must leave both the record and the task exactly as they were.
			if requeue_task
				&& let (Some(cid), Some(tid)) = (&convoy_id, &task_id)
				&& let Some(convoy) = store.convoys.iter().find(|c| &c.id == cid)
				&& let Some(task) = convoy.tasks.iter().find(|t| &t.id == tid)
			{
				if task.status != ConvoyTaskStatus::Escalated {
					return Err(format!(
						"cannot requeue escalation #{escalation_id}: task `{tid}` is {}, not escalated",
						task.status.as_str()
					));
				}
				// Attempt 0 marks records written before generations were recorded. With no
				// generation to compare, requeue is only safe while the task is still Escalated.
				if recorded_attempt != 0 && task.attempt != recorded_attempt {
					return Err(format!(
						"cannot requeue escalation #{escalation_id}: stale attempt {recorded_attempt} (current attempt {})",
						task.attempt
					));
				}
			}

			store.escalations[idx].resolved = true;
			store.escalations[idx].resolution = Some(resolution.clone());
			let updated = store.escalations[idx].clone();

			if requeue_task
				&& let (Some(cid), Some(tid)) = (&convoy_id, &task_id)
				&& let Some(convoy) = store.convoys.iter_mut().find(|c| &c.id == cid)
				&& let Some(task) = convoy.tasks.iter_mut().find(|t| &t.id == tid)
			{
				let old_attempt = task.attempt;
				let old_branch = task
					.branch
					.clone()
					.unwrap_or_else(|| "(unnamed branch)".to_string());
				let old_worktree = task
					.worktree_git_root
					.as_deref()
					.map(|path| path.display().to_string())
					.unwrap_or_else(|| "unrecorded worktree".to_string());
				task.prompt.push_str(&format!(
					"\n\n### Escalation #{escalation_id} Resolution from Mayor/Lead\n{}\n\
					 Previous generation attempt {old_attempt} used branch `{old_branch}` (worktree `{old_worktree}`); preserved in task history for inspection.\n",
					resolution
				));
				task.attempt = task.attempt.saturating_add(1);
				task.status = ConvoyTaskStatus::Pending;
				task.subagent_id = None;
				let entry = ConvoyTaskHistory {
					task_id: task.id.clone(),
					attempt: old_attempt,
					status: "escalated".to_string(),
					branch: task.branch.take(),
					commit_sha: task.commit_sha.take(),
					worktree_git_root: task.worktree_git_root.take(),
					artifact_summary: task.artifact_summary.take(),
					note: Some(format!("requeued by escalation #{escalation_id} resolution")),
					recorded_at_secs: unix_now(),
				};
				convoy.history.insert(0, entry);
			}

			Ok(updated)
		})?
}
