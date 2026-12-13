//! What a role and its model are actually allowed to call: the narrowed tool policy, the
//! compiled exposure plan, and the check that the spec's required tools survive both.

use std::collections::BTreeSet;

use rig::tool::ToolExecutionError;

use crate::tool_exposure::{
	TaskToolPolicy, ToolExposurePlan, compile_exposure_plan_for_model, narrow_child_policy,
};
use refinery_base::ModelSpec;
use refinery_base::{SwarmConfig, SwarmRole};
use refinery_tools::workspace::SwarmTaskContext;

use super::super::SubagentSpec;
use super::super::checks::resolve_subagent_model;
use super::LaunchPolicy;

/// The tools a prepared worker will actually be able to call, and the policy that produced them.
pub(super) struct Exposure {
	pub(super) model_spec: ModelSpec,
	pub(super) effective_policy: Option<TaskToolPolicy>,
	pub(super) plan: ToolExposurePlan,
	/// Every tool name the plan exposes, for the spec's own requirement and skill checks.
	pub(super) available: BTreeSet<String>,
}

/// Narrow the parent's policy, compile the plan for this role, depth and model, and fail the
/// launch when the plan cannot deliver what the spec asked for.
pub(super) fn resolve(
	spec: &SubagentSpec,
	role: &str,
	swarm_role: SwarmRole,
	policy: &LaunchPolicy,
	parent_ctx: Option<&SwarmTaskContext>,
	swarm_cfg: &SwarmConfig,
) -> Result<Exposure, ToolExecutionError> {
	let parent_policy = parent_ctx.and_then(|ctx| ctx.tool_policy.as_ref());
	let effective_policy = narrow_child_policy(parent_policy, spec.tool_policy.clone());
	let requests_mcp = effective_policy
		.as_ref()
		.and_then(|policy| policy.mcp_tools.as_ref())
		.is_some_and(|selectors| {
			selectors.iter().any(|selector| {
				!selector.trim().is_empty() && !selector.eq_ignore_ascii_case("none")
			})
		});
	let model_spec = resolve_subagent_model(spec.model.as_deref(), swarm_role, swarm_cfg)
		.map_err(ToolExecutionError::other)?;
	let plan = compile_exposure_plan_for_model(
		role,
		policy.depth,
		policy.max_depth,
		policy.autonomy.may_delegate,
		effective_policy.as_ref(),
		&swarm_cfg.worker_mcp_ceiling,
		&model_spec,
	);
	if requests_mcp && plan.mcp_tools.is_empty() {
		return Err(ToolExecutionError::other(
			"requested MCP tools are undiscovered or outside the configured worker ceiling; run /mcp discover [server|*] and check swarm.worker_mcp_ceiling",
		));
	}

	let mut available = BTreeSet::new();
	available.extend(plan.native_tools.iter().cloned());
	available.extend(plan.active_tools());
	let missing = spec
		.required_tools
		.iter()
		.filter(|name| !available.contains(name.as_str()))
		.cloned()
		.collect::<Vec<_>>();
	if !missing.is_empty() {
		return Err(ToolExecutionError::other(format!(
			"required tools are not exposed after role/model/MCP narrowing: {}",
			missing.join(", ")
		)));
	}

	Ok(Exposure {
		model_spec,
		effective_policy,
		plan,
		available,
	})
}
