//! Which worker may write: the active mutation-scope reservations and their guard.
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

use rig::tool::ToolExecutionError;

use crate::loop_v1::swarm::{
	SwarmRole,
	worktree::{HostWriteLease, TaskScope, acquire_host_write_lease},
};

pub(super) struct ActiveMutationReservation {
	pub(super) role: &'static str,
	pub(super) scope: TaskScope,
	_host_lease: Option<HostWriteLease>,
}

pub(super) static ACTIVE_MUTATION_RESERVATIONS: LazyLock<
	Mutex<HashMap<usize, ActiveMutationReservation>>,
> = LazyLock::new(|| Mutex::new(HashMap::new()));

pub(crate) fn release_worker_reservation(task_id: usize) {
	let removed = ACTIVE_MUTATION_RESERVATIONS
		.lock()
		.ok()
		.and_then(|mut map| map.remove(&task_id));
	drop(removed);
}

pub(crate) struct WorkerReservationGuard {
	task_id: usize,
}

impl Drop for WorkerReservationGuard {
	fn drop(&mut self) {
		release_worker_reservation(self.task_id);
	}
}

pub(super) fn acquire_worker_reservation(
	host_workspace: &std::path::Path,
	task_id: usize,
	role: &'static str,
	swarm_role: SwarmRole,
	scope: &TaskScope,
	uses_worktree: bool,
) -> Result<WorkerReservationGuard, ToolExecutionError> {
	if !swarm_role.mutates_workspace() {
		return Ok(WorkerReservationGuard { task_id });
	}

	let mut map = ACTIVE_MUTATION_RESERVATIONS
		.lock()
		.unwrap_or_else(|e| e.into_inner());

	for (&other_id, existing) in map.iter() {
		if let Some((mine, theirs)) = scope.overlaps_owns(&existing.scope) {
			return Err(ToolExecutionError::other(format!(
				"scope conflict before launch: requested owns path '{mine}' overlaps active/queued subagent #{other_id} ({}) owns path '{theirs}'",
				existing.role
			)));
		}
	}

	let host_lease = if !uses_worktree {
		Some(
			acquire_host_write_lease(host_workspace, task_id, role)
				.map_err(ToolExecutionError::other)?,
		)
	} else {
		None
	};

	map.insert(
		task_id,
		ActiveMutationReservation {
			role,
			scope: scope.clone(),
			_host_lease: host_lease,
		},
	);

	Ok(WorkerReservationGuard { task_id })
}
