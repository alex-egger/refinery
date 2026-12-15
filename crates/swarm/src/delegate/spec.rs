//! Subagent specifications, scope/lease reservations, launch preparation, and background enqueueing.
mod checks;
mod launch;
mod reservation;

pub(crate) use checks::*;
pub(crate) use launch::*;
pub(crate) use reservation::*;

use std::sync::atomic::Ordering;

use rig::tool::ToolExecutionError;
use serde::Deserialize;

use crate::{contract::AutonomyEnvelope, convoy::ConvoyAssignment};
use refinery_base::dotenv::Env;

use super::finish::finish_subagent;
use super::outcome::WorkerOutcome;
use super::runner::drive_subagent_execution;
use super::state::{QUEUED_SUBAGENTS, SUBAGENT_RECORDS};

#[derive(Debug, Clone, Default, Deserialize)]
pub struct SubagentSpec {
	/// Task prompt describing what this subagent should investigate or implement
	pub prompt: String,
	/// Optional canonical role: `research` (read-only, default), `polecat`/`engineer` (implementation), or a lead role.
	#[serde(default)]
	pub role: Option<String>,
	/// Optional model override (e.g. 'kimi', 'glm', 'cheap')
	#[serde(default)]
	pub model: Option<String>,
	/// Optional max tool-calling turns for this subagent (default: 120, max: 1000)
	#[serde(default)]
	pub max_turns: Option<usize>,
	/// Optional token budget for this subagent before graceful synthesis
	#[serde(default)]
	pub max_tokens: Option<u64>,
	/// Optional USD spend cap for this subagent before graceful synthesis
	#[serde(default)]
	pub max_cost_usd: Option<f64>,
	/// Tool names required to survive the final role/model/MCP exposure intersection.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub required_tools: Vec<String>,
	/// Isolate implementation roles in a fresh Git worktree (default: true).
	#[serde(default)]
	pub worktree: Option<bool>,
	/// Optional workspace paths this worker owns for mutation (exact path or descendant).
	#[serde(default)]
	pub owns: Option<Vec<String>>,
	/// Optional workspace paths this worker may read (`owns` paths are implicitly readable; empty = unrestricted).
	#[serde(default)]
	pub reads: Option<Vec<String>>,
	/// Internal Convoy binding; populated by `swarm_orchestrate`, not direct tool callers.
	#[serde(default, skip)]
	pub convoy_assignment: Option<ConvoyAssignment>,
	/// Internal Convoy goal this task serves; the budget hook says it again in a nudge and
	/// every `goal_restate_turns`, so a long worker does not drift from it.
	#[serde(default, skip)]
	pub goal: Option<String>,
	/// Internal frozen launch envelope; excluded from the tool JSON shape.
	#[serde(default, skip)]
	pub autonomy: Option<AutonomyEnvelope>,
	/// Optional tool exposure policy narrowing native tools and selecting permitted MCP tools.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub tool_policy: Option<crate::tool_exposure::TaskToolPolicy>,
	/// Skills to load into this worker's instructions, by name. A name that is not installed
	/// fails the launch before anything is reserved.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub skills: Vec<String>,
}

/// Allocate a worker ID and worktree, register its queued record and control handles, but do not
/// start the worker. Every launch must be either spawned or discarded exactly once.
pub(crate) fn prepare_subagent(
	spec: SubagentSpec,
	background: bool,
) -> Result<PreparedSubagentLaunch, ToolExecutionError> {
	let spec_snapshot = spec.clone();
	let prepared = prepare_subagent_launch(spec, background)?;
	Ok(PreparedSubagentLaunch {
		task_id: prepared.task_id,
		spec: spec_snapshot,
		prepared,
	})
}

/// Start a prepared worker and retain its join handle for bounded shutdown draining.
pub(crate) fn spawn_subagent(launch: PreparedSubagentLaunch, env: &Env) -> usize {
	let task_id = launch.task_id;
	let env_clone = env.clone();
	#[cfg(test)]
	TEST_SPAWN_CALLS.fetch_add(1, Ordering::SeqCst);
	let session_scope = launch.prepared.session_scope.clone();
	let run = async move {
		#[cfg(test)]
		TEST_DRIVE_STARTS.fetch_add(1, Ordering::SeqCst);
		let _ = drive_subagent_execution(launch.prepared, &env_clone).await;
	};
	let handle = refinery_tools::session::spawn_with_session_scope(session_scope, run);

	super::shutdown::track_background_task(task_id, handle);
	task_id
}

/// Clean up a worker that was prepared but never spawned (for example, whose Convoy binding was
/// rejected). The queued slot, scope reservation, and any host write lease are released, one
/// terminal failure event/counter is published, and the registry record and control handle are
/// removed exactly once. The isolated worktree and its branch are deliberately preserved for
/// inspection; neither is deleted here.
pub(crate) fn discard_unspawned_subagent(
	launch: PreparedSubagentLaunch,
	reason: &str,
) -> String {
	let task_id = launch.task_id;
	let background = launch.prepared.background;
	let git_note = launch.preserved_git_note();
	let model = launch.spec.model.as_deref().unwrap_or("role default");
	let error = format!(
		"subagent launch discarded before spawn (model `{model}`): {reason}; {git_note}"
	);

	release_worker_reservation(task_id);

	// Claim the queued record before touching counters so a repeated discard (or a late runner,
	// should one ever be attached) cannot double-publish a terminal transition.
	let queued = SUBAGENT_RECORDS
		.read()
		.map(|records| {
			records
				.iter()
				.any(|r| r.id == task_id && r.status == "queued")
		})
		.unwrap_or(false);
	if queued {
		QUEUED_SUBAGENTS.fetch_sub(1, Ordering::SeqCst);
		finish_subagent(task_id, WorkerOutcome::Failed(error.clone()), 0, background);
		if let Ok(mut records) = SUBAGENT_RECORDS.write() {
			records.retain(|r| r.id != task_id);
		}
	}
	error
}

/// Enqueue a subagent in the background worker pool and return its assigned task ID immediately.
///
/// Compatibility wrapper for callers that do not need to bind the worker ID before spawn.
pub fn enqueue_subagent(spec: SubagentSpec, env: &Env) -> Result<usize, ToolExecutionError> {
	let launch = prepare_subagent(spec, true)?;
	Ok(spawn_subagent(launch, env))
}
