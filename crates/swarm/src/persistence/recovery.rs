//! Startup recovery: counter repair, the groups a killed run left behind, and requeueing of
//! Running tasks.

use std::time::{SystemTime, UNIX_EPOCH};

use refinery_tools::process_tree::{RecordedGroup, SpawnGroup, end_recorded_group};

use crate::convoy::{
	ConvoyTaskHistory, ConvoyTaskStatus, ProcessGroupRecord, TaskFeedbackKind,
};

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

/// What ending the recorded groups did: how many were ended, how many belong to a session
/// that is still alive, and how many records left the snapshot for good.
pub(super) struct GroupRecovery {
	pub ended: usize,
	pub kept_alive: usize,
	pub cleared: usize,
}

/// End the process groups a killed run's workers left behind, and drop the records that can
/// never be acted on again. A record whose session is still alive — another terminal's
/// workers — stays on its task, so a later restart can still end it when that session is
/// gone. The group is only signalled when the record matches what /proc says now: the same
/// boot, the same leader start, a session no longer alive.
pub(super) fn end_orphaned_groups(store: &mut ConvoyStore) -> GroupRecovery {
	let mut stats = GroupRecovery {
		ended: 0,
		kept_alive: 0,
		cleared: 0,
	};
	for convoy in &mut store.convoys {
		for task in &mut convoy.tasks {
			if task.process_groups.is_empty() {
				continue;
			}
			let mut kept = Vec::new();
			for record in task.process_groups.drain(..) {
				match end_recorded(&record) {
					RecordedGroup::Ended => stats.ended += 1,
					RecordedGroup::SessionAlive => {
						stats.kept_alive += 1;
						kept.push(record);
					}
					RecordedGroup::IdReused | RecordedGroup::EarlierBoot => {}
				}
			}
			stats.cleared += task.process_groups.len();
			task.process_groups = kept;
		}
	}
	stats
}

/// The record's own facts, as the tools crate weighs them.
fn end_recorded(record: &ProcessGroupRecord) -> RecordedGroup {
	end_recorded_group(&SpawnGroup {
		pgid: record.pgid,
		leader_start_ticks: record.leader_start_ticks,
		boot_id: record.boot_id.clone(),
		session_pid: record.session_pid,
		session_start_ticks: record.session_start_ticks,
	})
}
