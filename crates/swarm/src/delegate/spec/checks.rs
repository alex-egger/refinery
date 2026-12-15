//! The checks before a batch: batch prevalidation, and per-child model and usage limits.
use rig::tool::ToolExecutionError;

use crate::worktree::{TaskScope, is_host_write_lease_held};
use refinery_base::Error;
use refinery_base::ModelSpec;
use refinery_base::{SwarmConfig, SwarmRole, swarm_config_snapshot};
use refinery_budget::{BudgetConfig, SubagentRunLimits};
use refinery_tools::workspace::{WORKSPACE_ROOT, current_task_context};

use super::SubagentSpec;
use super::launch::{resolve_effective_scope, resolve_launch_policy, use_auto_worktree};
use super::reservation::ACTIVE_MUTATION_RESERVATIONS;

/// Pre-validate a batch of specs for scope containment, autonomy lineage, turn caps, intra-batch
/// `owns` overlaps, duplicate `worktree = false` host writers, and active pool conflicts before
/// provisioning any worktree.
pub(crate) fn prevalidate_batch_specs(
	specs: &[SubagentSpec],
) -> Result<(), ToolExecutionError> {
	let swarm_cfg = swarm_config_snapshot();
	let parent_ctx = current_task_context();
	// Keep the historical parent gate even for an empty batch.
	resolve_launch_policy(
		None,
		None,
		SwarmRole::Research,
		parent_ctx.as_ref(),
		swarm_cfg.max_depth,
	)?;

	let mut mutating_batch: Vec<(usize, &'static str, TaskScope, bool)> = Vec::new();
	for (idx, spec) in specs.iter().enumerate() {
		if spec.prompt.trim().is_empty() {
			return Err(ToolExecutionError::other(
				"subagent prompt must not be empty",
			));
		}
		let (role, swarm_role) = refinery_base::role_launch::parse(spec.role.as_deref())?;
		resolve_launch_policy(
			spec.autonomy.as_ref(),
			spec.max_turns,
			swarm_role,
			parent_ctx.as_ref(),
			swarm_cfg.max_depth,
		)?;
		if let Some(m) = &spec.model {
			let _: ModelSpec = m.parse()?;
		}
		let scope = resolve_effective_scope(spec, swarm_role, parent_ctx.as_ref())?;
		if swarm_role.mutates_workspace() {
			let uses_worktree =
				use_auto_worktree(swarm_role, spec.worktree, swarm_cfg.auto_worktree);
			for (prev_idx, prev_role, prev_scope, prev_wt) in &mutating_batch {
				if !uses_worktree && !*prev_wt {
					return Err(ToolExecutionError::other(format!(
						"host write lease conflict in batch: tasks #{} ({prev_role}) and #{} ({role}) both request mutating host access (`worktree: false`); at most one mutating host worker may run at a time",
						prev_idx + 1,
						idx + 1
					)));
				}
				if let Some((mine, theirs)) = scope.overlaps_owns(prev_scope) {
					return Err(ToolExecutionError::other(format!(
						"scope conflict in batch before launch: task #{} ({role}) owns '{mine}' overlapping task #{} ({prev_role}) owns '{theirs}'",
						idx + 1,
						prev_idx + 1
					)));
				}
			}
			mutating_batch.push((idx, role, scope, uses_worktree));
		}
	}

	if !mutating_batch.is_empty() {
		let map = ACTIVE_MUTATION_RESERVATIONS
			.lock()
			.unwrap_or_else(|e| e.into_inner());
		for (idx, role, scope, uses_worktree) in &mutating_batch {
			for (&other_id, existing) in map.iter() {
				if let Some((mine, theirs)) = scope.overlaps_owns(&existing.scope) {
					return Err(ToolExecutionError::other(format!(
						"scope conflict before launch: batch task #{} ({role}) owns '{mine}' overlapping active/queued subagent #{other_id} ({}) owns '{theirs}'",
						idx + 1,
						existing.role
					)));
				}
			}
			if !uses_worktree && is_host_write_lease_held(&WORKSPACE_ROOT) {
				return Err(ToolExecutionError::other(format!(
					"host write lease conflict: batch task #{} ({role}) requested `worktree: false`, but another mutating host worker already holds exclusive host checkout write access",
					idx + 1
				)));
			}
		}
	}

	Ok(())
}

/// Resolve an optional model override without ever falling back to the root's expensive default.
/// A task that names no model of its own is answered from `[swarm.role_models]` first, so one
/// role can be sent somewhere cheaper than the tier default it would otherwise inherit.
pub(crate) fn resolve_subagent_model(
	model: Option<&str>,
	role: SwarmRole,
	config: &SwarmConfig,
) -> Result<ModelSpec, Error> {
	match model.map(str::trim).filter(|model| !model.is_empty()) {
		Some(model) => model.parse(),
		None => match config.role_models.get(role.as_str()) {
			Some(named) => Ok(named.clone()),
			None => Ok(role.default_model(config)),
		},
	}
}

/// Resolve per-child usage caps: task override, subagent default, then the legacy root fallback
/// applied by the budget hook.
pub(crate) fn resolve_subagent_usage_limits(
	max_turns: usize,
	requested_tokens: Option<u64>,
	requested_cost_usd: Option<f64>,
	role: SwarmRole,
	config: &BudgetConfig,
) -> SubagentRunLimits {
	SubagentRunLimits {
		max_turns,
		max_tokens: requested_tokens
			.filter(|&tokens| tokens > 0)
			.or(config.subagent_max_tokens)
			.or(Some(if role.mutates_workspace() {
				1_000_000
			} else {
				250_000
			})),
		max_cost_usd: requested_cost_usd
			.filter(|cost| cost.is_finite() && *cost > 0.0)
			.or(config.subagent_max_cost_usd),
	}
}
