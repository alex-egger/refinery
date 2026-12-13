//! Where a worker runs: its effective scope, the lease reserved for it, and the Git state
//! captured at launch.

use std::sync::atomic::Ordering;

use rig::tool::ToolExecutionError;

use crate::worktree::{
	TaskScope, TaskWorktree, create_task_worktree, head_commit_sha, resolve_repo_layout,
};
use refinery_base::{SwarmConfig, SwarmRole};
use refinery_tools::workspace::{SwarmTaskContext, WORKSPACE_ROOT};

use super::super::super::state::NEXT_TASK_ID;
use super::super::SubagentSpec;
use super::super::reservation::{WorkerReservationGuard, acquire_worker_reservation};
use super::{resolve_effective_scope, use_auto_worktree};

/// The resources a launch holds before it can be spawned: an ID, a lease, and a place to run.
pub(super) struct Placement {
	pub(super) task_id: usize,
	pub(super) reservation: WorkerReservationGuard,
	pub(super) scope: TaskScope,
	pub(super) task_worktree: Option<TaskWorktree>,
	pub(super) base_revision: Option<String>,
}

/// Resolve the scope, allocate the worker ID, then take the lease and the Git state that goes
/// with it. The scope is resolved before the ID is taken, so a scope failure consumes nothing.
pub(super) fn reserve(
	spec: &SubagentSpec,
	role: &'static str,
	swarm_role: SwarmRole,
	parent_ctx: Option<&SwarmTaskContext>,
	swarm_cfg: &SwarmConfig,
) -> Result<Placement, ToolExecutionError> {
	let scope = resolve_effective_scope(spec, swarm_role, parent_ctx)?;
	let uses_worktree = use_auto_worktree(swarm_role, spec.worktree, swarm_cfg.auto_worktree);

	let task_id = NEXT_TASK_ID.fetch_add(1, Ordering::Relaxed);
	let reservation = acquire_worker_reservation(
		&WORKSPACE_ROOT,
		task_id,
		role,
		swarm_role,
		&scope,
		uses_worktree,
	)?;

	let task_worktree = if uses_worktree {
		Some(
			create_task_worktree(&WORKSPACE_ROOT, &task_id.to_string())
				.map_err(ToolExecutionError::other)?,
		)
	} else {
		None
	};
	let base_revision = match &task_worktree {
		Some(wt) => Some(wt.base_commit.clone()),
		None => resolve_repo_layout(&WORKSPACE_ROOT)
			.and_then(|layout| head_commit_sha(&layout.git_root))
			.ok(),
	};

	Ok(Placement {
		task_id,
		reservation,
		scope,
		task_worktree,
		base_revision,
	})
}
