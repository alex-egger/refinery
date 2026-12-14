//! Convoy CRUD and dependency-wave scheduling operations.
//!
//! Every mutation goes through the persistence-backed write guard: in durable mode the candidate
//! state is atomically written before it becomes visible in memory, and write errors are returned
//! to callers (or, for legacy infallible facades, recorded as sticky health failures).

use std::collections::HashMap;

use crate::contract::{AutonomyEnvelope, default_task_contract};
use refinery_base::Error;
use refinery_base::error::Context as _;
use refinery_base::role_launch;

use super::{
	state::{fenced_task, fenced_task_mut, next_convoy_id, read_store, unix_now, write_store},
	touch_paths_overlap,
	types::{
		Convoy, ConvoyAssignment, ConvoyTask, ConvoyTaskSpec, ConvoyTaskStatus,
		ConvoyUpdateRejected,
	},
	validate_convoy_specs,
	validation::normalize_touch_path,
};

/// Create and register a validated [`Convoy`].
pub fn create_convoy(
	title: impl Into<String>,
	goal: impl Into<String>,
	specs: Vec<ConvoyTaskSpec>,
) -> Result<Convoy, Error> {
	validate_convoy_specs(&specs)?;
	// Resolve every role before taking the write guard so an unknown name cannot create
	// (or persist) a Convoy with a silently downgraded role.
	let roles = specs
		.iter()
		.map(|s| {
			role_launch::parse_convoy(s.role.as_deref())
				.context(format!("convoy task `{}`", s.id.trim()))
		})
		.collect::<Result<Vec<_>, _>>()?;
	// A task that may write must say what it owns. Without `touch_paths` its write scope is the
	// whole workspace, which is how two workers clobber each other and how a task reaches past
	// what it was asked to change.
	for (spec, role) in specs.iter().zip(roles.iter()) {
		if role.mutates_workspace()
			&& spec.touch_paths.iter().all(|path| path.trim().is_empty())
		{
			return Err(format!(
				"convoy task `{}` has the mutation-capable role `{}` and no `touch_paths`; name the paths it owns",
				spec.id.trim(),
				role.as_str()
			).into());
		}
	}
	let title = title.into();
	let goal = goal.into();
	let mut guard = write_store();

	guard.mutate(move |store| {
		let id = next_convoy_id(store);
		let tasks = specs
			.into_iter()
			.zip(roles)
			.map(|(s, role)| {
				let title = if s.title.trim().is_empty() {
					s.id.trim().to_string()
				} else {
					s.title.trim().to_string()
				};
				let contract = s.contract.clone().unwrap_or_else(|| {
					default_task_contract(&title, s.acceptance_filter.as_deref())
				});
				ConvoyTask {
					id: s.id.trim().to_string(),
					title,
					prompt: s.prompt,
					role,
					depends_on: s
						.depends_on
						.into_iter()
						.map(|d| d.trim().to_string())
						.filter(|d| !d.is_empty())
						.collect(),
					touch_paths: s
						.touch_paths
						.into_iter()
						.map(|p| normalize_touch_path(&p))
						.filter(|p| !p.is_empty())
						.collect(),
					acceptance_filter: s
						.acceptance_filter
						.map(|f| f.trim().to_string())
						.filter(|f| !f.is_empty()),
					model: s
						.model
						.map(|m| m.trim().to_string())
						.filter(|m| !m.is_empty()),
					max_turns: s.max_turns,
					attempt: 0,
					status: ConvoyTaskStatus::Pending,
					subagent_id: None,
					branch: None,
					commit_sha: None,
					worktree_git_root: None,
					artifact_summary: None,
					refinery_retries: 0,
					prior_feedback: Vec::new(),
					contract: Some(contract),
					autonomy: Some(s.autonomy.unwrap_or(AutonomyEnvelope::default())),
					tool_policy: s.tool_policy,
					evidence: Vec::new(),
					process_groups: Vec::new(),
				}
			})
			.collect();

		let convoy = Convoy {
			id,
			title,
			goal,
			tasks,
			created_at_secs: unix_now(),
			history: Vec::new(),
		};
		store.convoys.push(convoy.clone());
		convoy
	})
}

/// Upper bound on persisted pause flags, so a long-lived store cannot grow without limit.
const MAX_PAUSED_CONVOYS: usize = 512;

/// Persist the supervisor pause flag for one Convoy.
///
/// Pause must survive a restart: a process-local flag would silently resume automatic
/// advancement after the harness restarts, which is exactly what the operator asked to stop.
pub fn set_convoy_paused(convoy_id: &str, paused: bool) -> Result<(), Error> {
	let id = convoy_id.trim().to_string();
	if id.is_empty() {
		return Err("cannot change supervisor state for an empty convoy id".into());
	}
	let mut guard = write_store();
	guard.mutate(move |store| {
		store.paused_convoys.retain(|existing| existing != &id);
		if paused {
			store.paused_convoys.push(id);
			let overflow = store
				.paused_convoys
				.len()
				.saturating_sub(MAX_PAUSED_CONVOYS);
			if overflow > 0 {
				store.paused_convoys.drain(..overflow);
			}
		}
	})
}

/// Read the persisted supervisor pause flag for one Convoy; absent means running.
pub fn convoy_paused(convoy_id: &str) -> bool {
	let id = convoy_id.trim();
	read_store()
		.paused_convoys
		.iter()
		.any(|existing| existing == id)
}

pub fn list_convoys() -> Vec<Convoy> {
	read_store().convoys.clone()
}

pub fn get_convoy(convoy_id: &str) -> Option<Convoy> {
	read_store()
		.convoys
		.iter()
		.find(|c| c.id == convoy_id)
		.cloned()
}

/// Select `Pending` tasks in `convoy_id` whose dependencies have succeeded and whose `touch_paths`
/// do not collide with any currently `Running` or unmerged `ReadyForRefinery` task, marking the
/// selected wave `Running` atomically so concurrent callers never double-dispatch.
pub fn claim_ready_wave(convoy_id: &str) -> Result<Vec<(Convoy, ConvoyTask)>, Error> {
	let mut guard = write_store();
	guard.mutate(move |store| {
		let convoy = store
			.convoys
			.iter_mut()
			.find(|c| c.id == convoy_id)
			.ok_or_else(|| format!("unknown convoy `{convoy_id}`"))?;

		let status_by_id: HashMap<String, ConvoyTaskStatus> = convoy
			.tasks
			.iter()
			.map(|t| (t.id.clone(), t.status))
			.collect();

		// Track `touch_paths` already locked by in-flight or unmerged tasks so parallel Git worktrees
		// never modify the same file concurrently.
		let mut active_touch_sets: Vec<Vec<String>> = convoy
			.tasks
			.iter()
			.filter(|t| {
				t.role.mutates_workspace()
					&& matches!(
						t.status,
						ConvoyTaskStatus::Running | ConvoyTaskStatus::ReadyForRefinery
					)
			})
			.map(|t| t.touch_paths.clone())
			.collect();

		let mut selected_indices = Vec::new();
		for (idx, task) in convoy.tasks.iter().enumerate() {
			if task.status != ConvoyTaskStatus::Pending {
				continue;
			}
			// A dependency must be `Completed`, not merely `ReadyForRefinery`: a branch that has
			// not been merged is not on the base the dependent would build from, so starting it
			// early silently drops the upstream work.
			let deps_ready = task.depends_on.iter().all(|dep_id| {
				status_by_id
					.get(dep_id)
					.copied()
					.is_some_and(|status| status == ConvoyTaskStatus::Completed)
			});
			if !deps_ready {
				continue;
			}
			if task.role.mutates_workspace() && !task.touch_paths.is_empty() {
				let collides = active_touch_sets
					.iter()
					.any(|locked| touch_paths_overlap(locked, &task.touch_paths));
				if collides {
					continue;
				}
				active_touch_sets.push(task.touch_paths.clone());
			}
			selected_indices.push(idx);
		}

		for &idx in &selected_indices {
			// Bump the generation while the write lock is held, before the caller sees the
			// Running snapshot: callbacks from the previous generation become stale.
			convoy.tasks[idx].attempt = convoy.tasks[idx].attempt.saturating_add(1);
			convoy.tasks[idx].status = ConvoyTaskStatus::Running;
			// The superseded attempt's notes are dropped with it, so they are never delivered.
			crate::board::drop_task_notes(&convoy.id, &convoy.tasks[idx].id);
		}

		let snapshot = convoy.clone();
		Ok(selected_indices
			.into_iter()
			.map(|idx| (snapshot.clone(), snapshot.tasks[idx].clone()))
			.collect())
	})?
}

/// Fallible counterpart of [`update_convoy_task`]: returns an explicit durability error instead of
/// silently leaving an unpersisted memory-only mutation. For the tests.
#[cfg(test)]
pub fn try_update_convoy_task<F: FnOnce(&mut ConvoyTask)>(
	convoy_id: &str,
	task_id: &str,
	f: F,
) -> Result<Option<ConvoyTask>, Error> {
	let mut guard = write_store();
	guard.mutate(move |store| {
		let convoy = store.convoys.iter_mut().find(|c| c.id == convoy_id)?;
		let task = convoy.tasks.iter_mut().find(|t| t.id == task_id)?;
		f(task);
		Some(task.clone())
	})
}

/// Mutate a specific task inside `convoy_id`, unchecked. For the tests: a test holds no
/// generation to fence with, and reads a persistence failure as `None`.
#[cfg(test)]
pub fn update_convoy_task<F: FnOnce(&mut ConvoyTask)>(
	convoy_id: &str,
	task_id: &str,
	f: F,
) -> Option<ConvoyTask> {
	try_update_convoy_task(convoy_id, task_id, f).unwrap_or(None)
}

/// Collect all tasks across one or all Convoys currently in `ReadyForRefinery`.
pub fn collect_refinery_candidates(convoy_id: Option<&str>) -> Vec<(String, ConvoyTask)> {
	let store = read_store();
	let mut out = Vec::new();
	for convoy in &store.convoys {
		if let Some(filter_id) = convoy_id
			&& convoy.id != filter_id
		{
			continue;
		}
		for task in &convoy.tasks {
			if task.status == ConvoyTaskStatus::ReadyForRefinery && task.branch.is_some() {
				out.push((convoy.id.clone(), task.clone()));
			}
		}
	}
	out
}

/// Read a task only when the convoy/task IDs, generation, and (optionally) worker still match.
pub fn current_convoy_task(
	convoy_id: &str,
	task_id: &str,
	attempt: u64,
	subagent_id: Option<usize>,
) -> Result<ConvoyTask, ConvoyUpdateRejected> {
	let store = read_store();
	fenced_task(&store, convoy_id, task_id, attempt, subagent_id).cloned()
}

/// Checked counterpart of `current_convoy_task` for a dispatched assignment.
pub fn current_assignment_task(
	assignment: &ConvoyAssignment,
	subagent_id: usize,
) -> Result<ConvoyTask, ConvoyUpdateRejected> {
	current_convoy_task(
		&assignment.convoy_id,
		&assignment.task_id,
		assignment.attempt,
		Some(subagent_id),
	)
}

/// Mutate a task only if its generation still equals `attempt`.
///
/// Returns the distinct `ConvoyUpdateRejected` reason instead of invoking `f` for stale or
/// missing tasks, so late worker callbacks cannot overwrite a re-dispatched task. Persistence
/// failures are returned as `ConvoyUpdateRejected::PersistenceFailed` without changing state.
pub fn update_current_convoy_task<F: FnOnce(&mut ConvoyTask)>(
	convoy_id: &str,
	task_id: &str,
	attempt: u64,
	f: F,
) -> Result<ConvoyTask, ConvoyUpdateRejected> {
	update_current_convoy_task_inner(convoy_id, task_id, attempt, None, f)
}

/// Generation- and worker-checked mutation for completion paths.
pub fn update_current_convoy_task_for_subagent<F: FnOnce(&mut ConvoyTask)>(
	convoy_id: &str,
	task_id: &str,
	attempt: u64,
	subagent_id: usize,
	f: F,
) -> Result<ConvoyTask, ConvoyUpdateRejected> {
	update_current_convoy_task_inner(convoy_id, task_id, attempt, Some(subagent_id), f)
}

fn update_current_convoy_task_inner<F: FnOnce(&mut ConvoyTask)>(
	convoy_id: &str,
	task_id: &str,
	attempt: u64,
	subagent_id: Option<usize>,
	f: F,
) -> Result<ConvoyTask, ConvoyUpdateRejected> {
	let mut guard = write_store();
	guard
		.mutate(move |store| {
			let task = fenced_task_mut(store, convoy_id, task_id, attempt, subagent_id)?;
			f(task);
			Ok::<_, ConvoyUpdateRejected>(task.clone())
		})
		.map_err(|error| ConvoyUpdateRejected::PersistenceFailed(error.to_string()))?
}

/// Mutate the task bound to this dispatched assignment; stale generations are refused.
pub fn update_current_assignment_task<F: FnOnce(&mut ConvoyTask)>(
	assignment: &ConvoyAssignment,
	subagent_id: usize,
	f: F,
) -> Result<ConvoyTask, ConvoyUpdateRejected> {
	update_current_convoy_task_for_subagent(
		&assignment.convoy_id,
		&assignment.task_id,
		assignment.attempt,
		subagent_id,
		f,
	)
}
