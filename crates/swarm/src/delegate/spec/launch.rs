//! The launch: the two `Prepared…` types, the launch policy, `prepare_subagent_launch`, and the
//! test probes that count launches.
//!
//! Submodules:
//! - [`skills`]: the installed skills a launch asks for, and the tools each one names.
//! - [`exposure`]: the narrowed tool policy and the compiled exposure plan.
//! - [`workspace`]: scope, worker reservation, and the Git state captured at launch.
//! - [`registry`]: the registry record, control channels, and the queued event.
#[cfg(test)]
use std::sync::atomic::AtomicUsize;
#[cfg(test)]
use std::sync::atomic::Ordering;

use rig::tool::ToolExecutionError;
use tokio::sync::{mpsc, watch};

use crate::{
	contract::{AutonomyEnvelope, resolve_child_envelope},
	convoy::ConvoyAssignment,
	worktree::{TaskScope, TaskWorktree},
};
use refinery_base::ModelSpec;
use refinery_base::{SwarmRole, swarm_config_snapshot};
use refinery_budget::{MAX_SUBAGENT_TURNS_CEILING, SubagentRunLimits, active_budget};
use refinery_tools::{
	session::SessionScope,
	workspace::{
		SwarmTaskContext, WORKSPACE_ROOT, current_interactive_session, current_task_context,
	},
};

use super::SubagentSpec;
use super::checks::resolve_subagent_usage_limits;
use super::reservation::WorkerReservationGuard;

mod exposure;
mod registry;
mod skills;
mod workspace;

pub(crate) struct PreparedSubagent {
	pub(crate) task_id: usize,
	pub(crate) role: &'static str,
	pub(crate) swarm_role: SwarmRole,
	pub(crate) model_spec: ModelSpec,
	pub(crate) prompt: String,
	/// The skills named for this worker, each checked to be installed.
	pub(crate) skills: Vec<String>,
	pub(crate) limits: SubagentRunLimits,
	pub(crate) background: bool,
	pub(crate) cancel_rx: watch::Receiver<bool>,
	pub(crate) steer_rx: mpsc::UnboundedReceiver<String>,
	pub(crate) scope: TaskScope,
	pub(crate) base_revision: Option<String>,
	pub(crate) task_worktree: Option<TaskWorktree>,
	pub(crate) reservation: Option<WorkerReservationGuard>,
	pub(crate) convoy_assignment: Option<ConvoyAssignment>,
	pub(crate) depth: usize,
	/// Depth limit frozen at launch so nested children share one stable policy.
	pub(crate) max_depth: usize,
	/// Frozen policy attached to the child task context; descendants cannot widen it.
	pub(crate) autonomy: AutonomyEnvelope,
	pub(crate) effective_policy: Option<crate::tool_exposure::TaskToolPolicy>,
	pub(crate) exposure_plan: crate::tool_exposure::ToolExposurePlan,
	/// Complete originating session captured before the worker can outlive its tab.
	pub(crate) session_scope: SessionScope,
}

/// Decide worktree isolation from the typed role, not from a raw role string.
pub(crate) fn use_auto_worktree(
	role: SwarmRole,
	override_flag: Option<bool>,
	auto_worktree: bool,
) -> bool {
	role.mutates_workspace() && override_flag.unwrap_or(auto_worktree)
}

/// A fully prepared background worker that has not been spawned yet.
///
/// Convoy dispatch binds the allocated worker ID under its generation fence before calling
/// spawn_subagent, so a superseded claim can never leave an untracked worker running.
pub(crate) struct PreparedSubagentLaunch {
	pub(crate) task_id: usize,
	pub(crate) spec: SubagentSpec,
	pub(crate) prepared: PreparedSubagent,
}

impl PreparedSubagentLaunch {
	/// Git state intentionally left in place if this launch is discarded before spawn.
	pub(crate) fn preserved_git_note(&self) -> String {
		match &self.prepared.task_worktree {
			Some(wt) => format!(
				"worker branch `{}` and worktree `{}` preserved for inspection",
				wt.branch,
				wt.worktree_crate_root.display()
			),
			None => "no dedicated worker worktree was created".to_string(),
		}
	}
}

/// Test probes: a spawn call makes the worker eligible to drive immediately, so both counts must
/// still be zero at bind time and after a rejected binding.
#[cfg(test)]
pub(crate) static TEST_SPAWN_CALLS: AtomicUsize = AtomicUsize::new(0);
#[cfg(test)]
pub(crate) static TEST_DRIVE_STARTS: AtomicUsize = AtomicUsize::new(0);
#[cfg(test)]
pub(crate) fn test_spawn_calls() -> usize {
	TEST_SPAWN_CALLS.load(Ordering::SeqCst)
}
#[cfg(test)]
pub(crate) fn test_drive_starts() -> usize {
	TEST_DRIVE_STARTS.load(Ordering::SeqCst)
}
#[cfg(test)]
pub(crate) fn reset_test_launch_probe() {
	TEST_SPAWN_CALLS.store(0, Ordering::SeqCst);
	TEST_DRIVE_STARTS.store(0, Ordering::SeqCst);
}

pub(super) fn resolve_effective_scope(
	spec: &SubagentSpec,
	swarm_role: SwarmRole,
	parent_ctx: Option<&refinery_tools::workspace::SwarmTaskContext>,
) -> Result<TaskScope, ToolExecutionError> {
	let host_ws = parent_ctx.map_or(WORKSPACE_ROOT.as_path(), |p| p.root.as_path());
	let mut scope = if let Some(parent) = parent_ctx {
		let inherit_owns = swarm_role.mutates_workspace()
			|| matches!(swarm_role, SwarmRole::ConvoyLead | SwarmRole::RigLead);
		parent
			.scope
			.resolve_child_scope(
				host_ws,
				spec.owns.as_deref(),
				spec.reads.as_deref(),
				inherit_owns,
			)
			.map_err(ToolExecutionError::other)?
	} else {
		TaskScope::from_optional_for_workspace(
			host_ws,
			spec.owns.as_deref(),
			spec.reads.as_deref(),
		)
		.map_err(ToolExecutionError::other)?
	};
	if !swarm_role.mutates_workspace() {
		scope.read_only = true;
	}
	Ok(scope)
}

/// Launch policy derived from the caller's frozen envelope plus the explicit child request.
///
/// Batch prevalidation and single-launch preparation share this function so neither path can
/// silently skip an autonomy or turn-cap gate. The resulting envelope is frozen with the actual
/// launch turn budget, keeping descendants from regaining turns after a config change.
pub(super) struct LaunchPolicy {
	depth: usize,
	max_depth: usize,
	autonomy: AutonomyEnvelope,
	max_turns: usize,
}

pub(super) fn resolve_launch_policy(
	requested: Option<&AutonomyEnvelope>,
	explicit_max_turns: Option<usize>,
	swarm_role: SwarmRole,
	parent_ctx: Option<&SwarmTaskContext>,
	config_max_depth: usize,
) -> Result<LaunchPolicy, ToolExecutionError> {
	let parent = parent_ctx.and_then(|ctx| ctx.autonomy);
	if parent.is_some_and(|envelope| !envelope.may_delegate) {
		return Err(ToolExecutionError::other(
			"parent autonomy forbids delegation; finish this task or escalate instead"
				.to_string(),
		));
	}

	let depth = parent_ctx.map_or(1, |ctx| ctx.depth.saturating_add(1));
	// A legacy/synthetic context without an envelope froze its own depth ceiling at launch;
	// preserve that inheritance instead of silently adopting a later global config value.
	let effective_config_depth = match parent_ctx {
		Some(ctx) if ctx.autonomy.is_some() => config_max_depth,
		Some(ctx) => ctx.max_depth,
		None => config_max_depth,
	};
	let mut autonomy = resolve_child_envelope(
		parent.as_ref(),
		requested,
		swarm_role,
		depth,
		effective_config_depth,
	)
	.map_err(ToolExecutionError::other)?;

	let cap = autonomy.max_turns;
	if cap == Some(0) {
		return Err(ToolExecutionError::other(
			"autonomy max_turns must be greater than zero".to_string(),
		));
	}
	if let (Some(explicit), Some(cap)) = (explicit_max_turns, cap)
		&& explicit > cap
	{
		return Err(ToolExecutionError::other(format!(
			"requested max_turns {explicit} exceeds autonomy cap {cap}"
		)));
	}
	let budget_snapshot = active_budget().snapshot();
	let role_default_turns = if swarm_role.mutates_workspace() {
		80
	} else {
		30
	};
	let requested_turns = explicit_max_turns
		.or_else(|| (budget_snapshot.subagent_max_turns == 120).then_some(role_default_turns));
	let max_turns = budget_snapshot
		.resolve_subagent_turns(requested_turns)
		.clamp(1, MAX_SUBAGENT_TURNS_CEILING);
	let max_turns = cap.map_or(max_turns, |cap| max_turns.min(cap));
	autonomy.max_turns = Some(max_turns);

	Ok(LaunchPolicy {
		depth,
		max_depth: autonomy.max_depth,
		autonomy,
		max_turns,
	})
}

/// Allocate a worker ID and prepare execution without starting it.
pub(crate) fn prepare_subagent_launch(
	spec: SubagentSpec,
	background: bool,
) -> Result<PreparedSubagent, ToolExecutionError> {
	let prompt = spec.prompt.trim().to_string();
	if prompt.is_empty() {
		return Err(ToolExecutionError::other(
			"subagent prompt must not be empty",
		));
	}
	let (role, swarm_role) = refinery_base::role_launch::parse(spec.role.as_deref())
		.map_err(ToolExecutionError::other)?;

	// Skills are checked here, before a worker ID, a worktree or a lease is taken.
	let skills = skills::resolve(&spec)?;

	let swarm_cfg = swarm_config_snapshot();
	let parent_ctx = current_task_context();
	// Session attribution is orthogonal to worktree lineage: capture it where the record is
	// registered so nested workers inherit the original interactive session.
	let interactive_session = current_interactive_session();
	let session_scope = SessionScope::capture();

	// Resolve lineage before finalizing any turn limit or acquiring scope/worktree resources.
	// Re-reading global config later would let a mid-flight change widen a frozen envelope.
	let policy = resolve_launch_policy(
		spec.autonomy.as_ref(),
		spec.max_turns,
		swarm_role,
		parent_ctx.as_ref(),
		swarm_cfg.max_depth,
	)?;
	if policy.depth > policy.max_depth {
		return Err(ToolExecutionError::other(format!(
			"maximum swarm depth {} reached; finish this task or escalate instead of delegating",
			policy.max_depth
		)));
	}
	let exposure = exposure::resolve(
		&spec,
		role,
		swarm_role,
		&policy,
		parent_ctx.as_ref(),
		&swarm_cfg,
	)?;
	skills::check_named_tools(&skills, role, &exposure.available)?;

	let limits = resolve_subagent_usage_limits(
		policy.max_turns,
		spec.max_tokens,
		spec.max_cost_usd,
		swarm_role,
		&active_budget().snapshot(),
	);

	let placement =
		workspace::reserve(&spec, role, swarm_role, parent_ctx.as_ref(), &swarm_cfg)?;
	let queued = registry::announce(registry::Registration {
		task_id: placement.task_id,
		role,
		model: &exposure.model_spec,
		prompt: &prompt,
		background,
		interactive_session,
		max_turns: policy.max_turns,
		scope: &placement.scope,
		task_worktree: placement.task_worktree.as_ref(),
		base_revision: placement.base_revision.as_deref(),
		required_tools: &spec.required_tools,
	});

	Ok(PreparedSubagent {
		task_id: placement.task_id,
		role,
		swarm_role,
		model_spec: exposure.model_spec,
		prompt,
		skills: skills.names,
		limits,
		background,
		cancel_rx: queued.cancel_rx,
		steer_rx: queued.steer_rx,
		scope: placement.scope,
		base_revision: placement.base_revision,
		task_worktree: placement.task_worktree,
		reservation: Some(placement.reservation),
		convoy_assignment: spec.convoy_assignment,
		depth: policy.depth,
		max_depth: policy.max_depth,
		autonomy: policy.autonomy,
		session_scope,
		effective_policy: exposure.effective_policy,
		exposure_plan: exposure.plan,
	})
}
