//! Startup recovery: counter repair and requeueing of Running tasks.

use std::time::{SystemTime, UNIX_EPOCH};

use crate::swarm::convoy::{ConvoyTaskHistory, ConvoyTaskStatus, TaskFeedbackKind};

use super::schema::ConvoyStore;

fn unix_now() -> u64 {
	SystemTime::now()
		.duration_since(UNIX_EPOCH)
		.map(|d| d.as_secs())
		.unwrap_or(0)
}

pub(super) fn repair_counters(store: &mut ConvoyStore) -> bool {
	let mut convoy_floor = store.next_convoy_num.max(1);
	for convoy in &store.convoys {
		if let Some(n) = convoy.id.strip_prefix("convoy-")
			&& let Ok(n) = n.parse::<u64>()
		{
			convoy_floor = convoy_floor.max(n.saturating_add(1));
		}
	}
	let mut escalation_floor = store.next_escalation_id.max(1);
	for escalation in &store.escalations {
		escalation_floor = escalation_floor.max(
			u64::try_from(escalation.id)
				.unwrap_or(u64::MAX)
				.saturating_add(1),
		);
	}
	let repaired =
		store.next_convoy_num != convoy_floor || store.next_escalation_id != escalation_floor;
	store.next_convoy_num = convoy_floor;
	store.next_escalation_id = escalation_floor;
	repaired
}

pub(super) fn count_status(store: &ConvoyStore, status: ConvoyTaskStatus) -> usize {
	store
		.convoys
		.iter()
		.flat_map(|convoy| convoy.tasks.iter())
		.filter(|task| task.status == status)
		.count()
}

/// Requeue every persisted Running task at a fresh generation.
///
/// Previous branch/worktree/commit/result pointers move into task history; current launch/result
/// fields are cleared so no stale callback or Refinery pass can act on the old generation.
pub(super) fn requeue_running_tasks(store: &mut ConvoyStore) -> usize {
	let mut requeued = 0usize;
	for convoy in &mut store.convoys {
		for idx in 0..convoy.tasks.len() {
			let entry = {
				let task = &mut convoy.tasks[idx];
				if task.status != ConvoyTaskStatus::Running {
					continue;
				}
				let old_attempt = task.attempt;
				task.record_feedback(
					TaskFeedbackKind::RestartRecovery,
					old_attempt,
					format!(
						"Restart recovery: the harness restarted while attempt {old_attempt} was `Running`. It is now requeued as attempt {} (previous branch/worktree/commit pointers are preserved in task history). Re-inspect the old worktree if needed; this task was NOT auto-dispatched.",
						old_attempt.saturating_add(1)
					),
				);
				task.attempt = task.attempt.saturating_add(1);
				task.status = ConvoyTaskStatus::Pending;
				task.subagent_id = None;
				// The Refinery retry budget is deliberately NOT refunded: a restart must not buy a
				// task another round of automatic fix-ups it had already spent.
				ConvoyTaskHistory {
					task_id: task.id.clone(),
					attempt: old_attempt,
					status: "running".to_string(),
					branch: task.branch.take(),
					commit_sha: task.commit_sha.take(),
					worktree_git_root: task.worktree_git_root.take(),
					artifact_summary: task.artifact_summary.take(),
					note: Some("requeued after harness restart".to_string()),
					recorded_at_secs: unix_now(),
				}
			};
			convoy.history.insert(0, entry);
			requeued += 1;
		}
	}
	requeued
}
