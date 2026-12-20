//! Create/formula argument handling for `swarm_orchestrate`.
//!
//! Keeps Convoy construction out of the big action dispatcher so both the
//! native tool and TUI slash commands share one validated creation path.

use super::{
	contract::{AutonomyEnvelope, validate_no_amplification},
	convoy::{ConvoyTaskSpec, create_convoy},
	formulas::instantiate_formula,
	orchestrate::SwarmOrchestrateArgs,
};
use refinery_base::Error;
use refinery_base::error::Context as _;
use refinery_tools::workspace::current_task_context;

/// Validate every explicit task envelope against the caller's frozen launch policy before any
/// Convoy is created. Dispatch remains the authoritative second gate.
fn validate_against_parent(
	tasks: &[ConvoyTaskSpec],
	parent: Option<&AutonomyEnvelope>,
) -> Result<(), Error> {
	let Some(parent) = parent else {
		return Ok(());
	};
	if !parent.may_delegate {
		return Err(
			"parent autonomy forbids Convoy creation; finish this task or escalate instead"
				.into(),
		);
	}
	if parent.max_turns == Some(0) {
		return Err("parent autonomy max_turns must be greater than zero".into());
	}
	for task in tasks {
		let id = task.id.trim();
		if let Some(requested) = &task.autonomy {
			validate_no_amplification(Some(parent), Some(requested))
				.context(format!("convoy task `{id}`"))?;
		}
		let cap = task
			.autonomy
			.and_then(|envelope| envelope.max_turns)
			.or(parent.max_turns);
		if let (Some(cap), Some(explicit)) = (cap, task.max_turns)
			&& explicit > cap
		{
			return Err(format!(
				"convoy task `{id}`: max_turns {explicit} exceeds autonomy cap {cap}"
			)
			.into());
		}
	}
	Ok(())
}

/// Under a persisted parent envelope, neutral Convoy defaults would reintroduce the parent's
/// (or a wider default) turn budget at dispatch. Persist the parent policy instead so dispatch
/// can only narrow it.
fn inherit_parent_autonomy(tasks: &mut [ConvoyTaskSpec], parent: Option<&AutonomyEnvelope>) {
	if let Some(parent) = parent {
		for task in tasks {
			if task.autonomy.is_none() {
				task.autonomy = Some(*parent);
			}
		}
	}
}
fn inherit_parent_tool_policy(
	tasks: &mut [ConvoyTaskSpec],
	parent: Option<&super::tool_exposure::TaskToolPolicy>,
) {
	if let Some(parent) = parent {
		for task in tasks {
			task.tool_policy = super::tool_exposure::narrow_child_policy(
				Some(parent),
				task.tool_policy.take(),
			);
		}
	}
}

fn required_field<'a>(value: Option<&'a str>, name: &str) -> Result<&'a str, Error> {
	value
		.map(str::trim)
		.filter(|value| !value.is_empty())
		.ok_or_else(|| format!("`{name}` is required for create/formula"))
		.map_err(Error::from)
}

/// Create a Convoy from explicit `tasks` or from a named built-in `formula`,
/// then render/dispatch the result through the shared create finalizer.
pub(crate) fn run<'a>(
	args: &'a SwarmOrchestrateArgs,
) -> refinery_base::BoxedFuture<'a, Result<String, Error>> {
	std::boxed::Box::pin(run_chain(args))
}

async fn run_chain(args: &SwarmOrchestrateArgs) -> Result<String, Error> {
	let title = required_field(args.title.as_deref(), "title")?;
	let goal = required_field(args.goal.as_deref(), "goal")?;

	let mut tasks = match args.tasks.clone() {
		Some(tasks) => tasks,
		None => {
			let formula = required_field(args.formula.as_deref(), "formula")?;
			instantiate_formula(
				formula,
				goal,
				args.targets.as_deref().unwrap_or_default(),
				args.acceptance_filter.clone(),
			)?
		}
	};

	// Legacy swarm tasks carry only `max_depth` in their task-local context. Synthesize the old
	// neutral envelope from it so Convoy children are frozen at the caller's depth instead of
	// silently inheriting the global ceiling. A task with no context at all is still unconstrained.
	let parent_ctx = current_task_context();
	let parent_autonomy = parent_ctx.as_ref().map(|ctx| {
		ctx.autonomy.unwrap_or(AutonomyEnvelope {
			max_depth: ctx.max_depth,
			..AutonomyEnvelope::default()
		})
	});
	let parent_tool_policy = parent_ctx.as_ref().and_then(|ctx| ctx.tool_policy.as_ref());
	validate_against_parent(&tasks, parent_autonomy.as_ref())?;
	inherit_parent_autonomy(&mut tasks, parent_autonomy.as_ref());
	inherit_parent_tool_policy(&mut tasks, parent_tool_policy);

	let convoy = create_convoy(title, goal, tasks)?;
	super::orchestrate_create::finish_create(
		convoy,
		args.dispatch.unwrap_or(true),
		args.json_output.unwrap_or(false),
	)
	.await
}

#[cfg(test)]
mod tests;
