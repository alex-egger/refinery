//! The launch: the two `Prepared…` types, the launch policy, `prepare_subagent_launch`, and the
//! test probes that count launches.
#[cfg(test)]
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;

use rig::tool::ToolExecutionError;
use tokio::sync::{mpsc, watch};

use crate::loop_v1::{
	budget::{MAX_SUBAGENT_TURNS_CEILING, SubagentRunLimits, active_budget},
	model::ModelSpec,
	session::SessionScope,
	swarm::{
		SwarmRole,
		contract::{AutonomyEnvelope, resolve_child_envelope},
		convoy::ConvoyAssignment,
		swarm_config_snapshot,
		worktree::{TaskScope, TaskWorktree, head_commit_sha, resolve_repo_layout},
	},
	tools::workspace::{
		SwarmTaskContext, WORKSPACE_ROOT, current_interactive_session, current_task_context,
	},
};

use super::super::control::{SUBAGENT_HANDLES, SubagentControlHandle};
use super::super::state::{
	NEXT_TASK_ID, QUEUED_SUBAGENTS, SUBAGENT_EVENT_TX, SubagentNotification, SubagentRecord,
	register_subagent_record,
};
use super::SubagentSpec;
use super::checks::{resolve_subagent_model, resolve_subagent_usage_limits};
use super::reservation::{WorkerReservationGuard, acquire_worker_reservation};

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
	pub(crate) effective_policy:
		Option<crate::loop_v1::swarm::types::tool_exposure::TaskToolPolicy>,
	pub(crate) exposure_plan: crate::loop_v1::swarm::types::tool_exposure::ToolExposurePlan,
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
	parent_ctx: Option<&crate::loop_v1::tools::workspace::SwarmTaskContext>,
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

	let (role, swarm_role) = crate::loop_v1::swarm::role_launch::parse(spec.role.as_deref())
		.map_err(ToolExecutionError::other)?;

	// Skills are checked here, before a worker ID, a worktree or a lease is taken.
	let installed =
		crate::loop_v1::skills::discover(&crate::loop_v1::tools::workspace::workspace_root());
	let mut skills: Vec<String> = Vec::new();
	// What each method tells its reader to call, so the pack can be checked against it below.
	let mut skill_tools: Vec<(String, std::collections::BTreeSet<&'static str>)> = Vec::new();
	for name in spec
		.skills
		.iter()
		.map(|name| name.trim())
		.filter(|name| !name.is_empty())
	{
		if skills.iter().any(|known| known == name) {
			continue;
		}
		let skill =
			crate::loop_v1::skills::find(&installed.skills, name).ok_or_else(|| {
				ToolExecutionError::other(crate::loop_v1::skills::unknown_skill(
					name, &installed,
				))
			})?;
		let named = skill
			.body()
			.map(|body| crate::loop_v1::skills::native_tools_named(&body))
			.unwrap_or_default();
		skills.push(name.to_string());
		skill_tools.push((name.to_string(), named));
	}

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
	let max_turns = policy.max_turns;
	let max_depth = policy.max_depth;
	let depth = policy.depth;
	if depth > max_depth {
		return Err(ToolExecutionError::other(format!(
			"maximum swarm depth {max_depth} reached; finish this task or escalate instead of delegating"
		)));
	}
	let parent_policy = parent_ctx.as_ref().and_then(|c| c.tool_policy.as_ref());
	let effective_policy = crate::loop_v1::swarm::types::tool_exposure::narrow_child_policy(
		parent_policy,
		spec.tool_policy.clone(),
	);
	let requests_mcp = effective_policy
		.as_ref()
		.and_then(|policy| policy.mcp_tools.as_ref())
		.is_some_and(|selectors| {
			selectors.iter().any(|selector| {
				!selector.trim().is_empty() && !selector.eq_ignore_ascii_case("none")
			})
		});
	let model_spec = resolve_subagent_model(spec.model.as_deref(), swarm_role, &swarm_cfg)
		.map_err(ToolExecutionError::other)?;
	let exposure_plan =
		crate::loop_v1::swarm::types::tool_exposure::compile_exposure_plan_for_model(
			role,
			depth,
			max_depth,
			policy.autonomy.may_delegate,
			effective_policy.as_ref(),
			&swarm_cfg.worker_mcp_ceiling,
			&model_spec,
		);
	if requests_mcp && exposure_plan.mcp_tools.is_empty() {
		return Err(ToolExecutionError::other(
			"requested MCP tools are undiscovered or outside the configured worker ceiling; run /mcp discover [server|*] and check swarm.worker_mcp_ceiling",
		));
	}

	let model_spec = resolve_subagent_model(spec.model.as_deref(), swarm_role, &swarm_cfg)
		.map_err(ToolExecutionError::other)?;
	let mut available_tools = std::collections::BTreeSet::new();
	available_tools.extend(exposure_plan.native_tools.iter().cloned());
	available_tools.extend(exposure_plan.active_tools());
	let missing_tools = spec
		.required_tools
		.iter()
		.filter(|name| !available_tools.contains(name.as_str()))
		.cloned()
		.collect::<Vec<_>>();
	if !missing_tools.is_empty() {
		return Err(ToolExecutionError::other(format!(
			"required tools are not exposed after role/model/MCP narrowing: {}",
			missing_tools.join(", ")
		)));
	}
	// A method may only go to a role that is given what it names: a pack without `csv_profile`
	// cannot run a method built on profiling a table, and the worker would be told to call a tool
	// that answers "withheld by the active role/model tool policy".
	for (name, named) in &skill_tools {
		let missing: Vec<&str> = named
			.iter()
			.copied()
			.filter(|tool| !available_tools.contains(*tool))
			.collect();
		if !missing.is_empty() {
			let owner = crate::loop_v1::swarm::specialist_role_for_skill(name)
				.map(|owner| format!(" Its method belongs to the `{owner}` role."))
				.unwrap_or_default();
			return Err(ToolExecutionError::other(format!(
				"skill `{name}` names tools the `{role}` role is not given: {}.{owner}",
				missing.join(", ")
			)));
		}
	}
	let limits = resolve_subagent_usage_limits(
		max_turns,
		spec.max_tokens,
		spec.max_cost_usd,
		swarm_role,
		&active_budget().snapshot(),
	);

	let scope = resolve_effective_scope(&spec, swarm_role, parent_ctx.as_ref())?;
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
			crate::loop_v1::swarm::worktree::create_task_worktree(
				&WORKSPACE_ROOT,
				&task_id.to_string(),
			)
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

	QUEUED_SUBAGENTS.fetch_add(1, Ordering::SeqCst);

	register_subagent_record(SubagentRecord {
		id: task_id,
		role: role.to_string(),
		model: model_spec.to_string(),
		prompt: prompt.clone(),
		status: "queued".to_string(),
		background,
		interactive_session,

		elapsed_ms: 0,
		turns_used: 0,
		max_turns,
		tokens_used: 0,
		prompt_tokens: None,
		completion_tokens: None,
		cached_tokens: 0,
		cost_usd: 0.0,
		cost_reported: false,
		retries: 0,
		budget_exhausted: None,
		result: None,
		structured: None,
		error: None,
		steering_notes: Vec::new(),
		owns: scope.owns.clone(),
		reads: scope.reads.clone(),
		branch: task_worktree.as_ref().map(|wt| wt.branch.clone()),
		worktree: task_worktree
			.as_ref()
			.map(|wt| wt.worktree_crate_root.display().to_string()),
		base_revision: base_revision.clone(),
		head_revision: None,
		changed_files: Vec::new(),
		off_scope_files: Vec::new(),
		diff_stat: None,
		verification: Default::default(),
		landed_revision: None,
		required_tools: spec.required_tools.clone(),
	});

	let (cancel_tx, cancel_rx) = watch::channel(false);
	let (steer_tx, steer_rx) = mpsc::unbounded_channel();
	if let Ok(mut handles) = SUBAGENT_HANDLES.write() {
		handles.push((
			task_id,
			SubagentControlHandle {
				cancel_tx,
				steer_tx,
			},
		));
	}

	let _ = SUBAGENT_EVENT_TX.send(SubagentNotification::Queued { id: task_id });

	Ok(PreparedSubagent {
		task_id,
		role,
		swarm_role,
		model_spec,
		prompt,
		skills,
		limits,
		background,
		cancel_rx,
		steer_rx,
		scope,
		base_revision,
		task_worktree,
		reservation: Some(reservation),
		convoy_assignment: spec.convoy_assignment,
		depth,
		max_depth,
		autonomy: policy.autonomy,
		session_scope,
		effective_policy,
		exposure_plan,
	})
}
