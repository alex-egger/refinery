//! Background dispatch of dependency-ready Convoy waves.

use crate::loop_v1::{
	dotenv::Env,
	swarm::delegate::{
		SubagentSpec, discard_unspawned_subagent, prepare_subagent, spawn_subagent,
	},
	swarm::{
		SwarmConfig,
		convoy::{
			Convoy, ConvoyAssignment, ConvoyTask, claim_ready_wave,
			compose_convoy_task_prompt, get_convoy, record_escalation_checked,
			update_current_convoy_task,
		},
		swarm_config_snapshot,
	},
};

#[cfg(test)]
mod probe {
	use std::sync::{
		Barrier, LazyLock,
		atomic::{AtomicBool, AtomicUsize, Ordering},
	};

	/// Simulate a concurrent requeue between worker preparation and ID binding.
	pub(super) static STALE_AFTER_PREPARE: AtomicBool = AtomicBool::new(false);
	/// Simulate another worker binding itself after preparation but before this launch's bind.
	pub(super) static BOUND_AFTER_PREPARE: AtomicBool = AtomicBool::new(false);
	/// Pause an automatic dispatch immediately before its atomic running-check/claim section.
	pub(super) static PARK_BEFORE_AUTOMATIC_CLAIM: AtomicBool = AtomicBool::new(false);
	pub(super) static AUTOMATIC_CLAIM_PARKED: LazyLock<Barrier> =
		LazyLock::new(|| Barrier::new(2));
	pub(super) static AUTOMATIC_CLAIM_RELEASE: LazyLock<Barrier> =
		LazyLock::new(|| Barrier::new(2));
	pub(super) static PREPARED_ID: AtomicUsize = AtomicUsize::new(0);
	pub(super) static SPAWN_CALLS_AT_BIND: AtomicUsize = AtomicUsize::new(0);
	pub(super) static DRIVE_STARTS_AT_BIND: AtomicUsize = AtomicUsize::new(0);

	pub(super) fn reset() {
		BOUND_AFTER_PREPARE.store(false, Ordering::SeqCst);
		PARK_BEFORE_AUTOMATIC_CLAIM.store(false, Ordering::SeqCst);
		STALE_AFTER_PREPARE.store(false, Ordering::SeqCst);
		PREPARED_ID.store(0, Ordering::SeqCst);
		SPAWN_CALLS_AT_BIND.store(0, Ordering::SeqCst);
		DRIVE_STARTS_AT_BIND.store(0, Ordering::SeqCst);
	}
}

/// Outcome of the generation-fenced worker-ID binding step.
enum BindOutcome {
	Bound,
	/// The task's generation is unchanged and another worker is already installed.
	AlreadyBound,
	Rejected(String),
}

/// Read-only pre-check avoiding even a no-op store write on the losing side of a same-generation
/// race. The fenced bind below still handles a worker that appears after this read.
fn same_attempt_worker_bound(convoy_id: &str, task: &ConvoyTask) -> bool {
	get_convoy(convoy_id)
		.and_then(|convoy| {
			convoy
				.tasks
				.into_iter()
				.find(|current| current.id == task.id)
		})
		.is_some_and(|current| {
			current.attempt == task.attempt && current.subagent_id.is_some()
		})
}

/// Build a Convoy task's launch spec. Kept pure so autonomy/scope propagation can be asserted
/// without spawning a worker or contacting a provider.
fn dispatch_spec(convoy: &Convoy, task: &ConvoyTask, cfg: &SwarmConfig) -> SubagentSpec {
	let assignment = ConvoyAssignment {
		convoy_id: convoy.id.clone(),
		task_id: task.id.clone(),
		attempt: task.attempt,
	};
	// A role-derived default is not an explicit override: narrow it to the persisted envelope so
	// dispatch never errors on its own default. Explicit task values stay authoritative.
	let default_turns = task
		.role
		.default_max_turns(cfg.max_depth.saturating_mul(30));
	let max_turns = task.max_turns.or_else(|| {
		Some(
			task.autonomy
				.and_then(|envelope| envelope.max_turns)
				.map_or(default_turns, |cap| default_turns.min(cap)),
		)
	});
	SubagentSpec {
		prompt: compose_convoy_task_prompt(convoy, task),
		role: Some(task.role.as_str().to_string()),
		model: Some(
			task.model
				.clone()
				.unwrap_or_else(|| task.role.default_model(cfg).to_string()),
		),
		max_turns,
		max_tokens: None,
		max_cost_usd: None,
		worktree: Some(task.role.mutates_workspace() && cfg.auto_worktree),
		// Convoy `touch_paths` are the child's write scope; research workers stay
		// unrestricted so their read surface is unchanged.
		owns: (task.role.mutates_workspace() && !task.touch_paths.is_empty())
			.then(|| task.touch_paths.clone()),
		autonomy: task.autonomy,
		convoy_assignment: Some(assignment),
		tool_policy: task.tool_policy.clone(),
		..SubagentSpec::default()
	}
}

/// Manually dispatch one dependency-ready, path-disjoint wave as background subagents.
///
/// Manual dispatch retains its ungated behavior and explicitly resumes automatic advancement.
pub(crate) fn dispatch_ready_wave(env: &Env, convoy_id: &str) -> Result<String, String> {
	super::control::resume_convoy(convoy_id);
	let wave = claim_ready_wave(convoy_id)?;
	dispatch_claimed_wave(env, convoy_id, wave)
}

/// Automatically dispatch only if the supervisor admits the synchronous claim. `Ok(None)` means
/// paused: no task was claimed and no worker preparation or provider activity occurred.
pub(super) fn dispatch_ready_wave_automatic(
	env: &Env,
	convoy_id: &str,
) -> Result<Option<String>, String> {
	#[cfg(test)]
	if probe::PARK_BEFORE_AUTOMATIC_CLAIM.swap(false, std::sync::atomic::Ordering::SeqCst) {
		probe::AUTOMATIC_CLAIM_PARKED.wait();
		probe::AUTOMATIC_CLAIM_RELEASE.wait();
	}
	let Some(wave) =
		super::control::claim_automatic(convoy_id, || claim_ready_wave(convoy_id))?
	else {
		return Ok(None);
	};
	dispatch_claimed_wave(env, convoy_id, wave).map(Some)
}

fn dispatch_claimed_wave(
	env: &Env,
	convoy_id: &str,
	wave: Vec<(Convoy, ConvoyTask)>,
) -> Result<String, String> {
	if wave.is_empty() {
		return Ok(format!(
			"No dependency-ready tasks in `{convoy_id}` (tasks may be running, blocked, awaiting Refinery, or complete)."
		));
	}

	let cfg = swarm_config_snapshot();
	let mut launched = Vec::new();
	let mut failures = Vec::new();
	for (convoy, task) in wave {
		let spec = dispatch_spec(&convoy, &task, &cfg);
		let launch = match prepare_subagent(spec, true) {
			Ok(launch) => launch,
			Err(error) => {
				let message = error.to_string();
				let _ = record_escalation_checked(
					None,
					Some(convoy_id.to_string()),
					Some(task.id.clone()),
					task.attempt,
					None,
					format!("Failed to launch `{}`", task.id),
					message.clone(),
					vec!["Fix the launch error and dispatch the Convoy again.".to_string()],
				);
				failures.push(format!("{}: {message}", task.id));
				continue;
			}
		};

		#[cfg(test)]
		{
			use crate::loop_v1::swarm::convoy::try_update_convoy_task;
			use crate::loop_v1::swarm::delegate::{test_drive_starts, test_spawn_calls};
			use std::sync::atomic::Ordering;

			probe::PREPARED_ID.store(launch.task_id, Ordering::SeqCst);
			probe::SPAWN_CALLS_AT_BIND.store(test_spawn_calls(), Ordering::SeqCst);
			probe::DRIVE_STARTS_AT_BIND.store(test_drive_starts(), Ordering::SeqCst);
			if probe::STALE_AFTER_PREPARE.swap(false, Ordering::SeqCst)
				&& let Err(error) = try_update_convoy_task(convoy_id, &task.id, |t| {
					t.attempt = t.attempt.saturating_add(1);
				}) {
				panic!("test stale-claim hook failed: {error}");
			}
			if probe::BOUND_AFTER_PREPARE.swap(false, Ordering::SeqCst)
				&& let Err(error) = try_update_convoy_task(convoy_id, &task.id, |t| {
					t.subagent_id = Some(99_991);
					t.branch = Some("loop/task-existing".into());
					t.artifact_summary = Some("original worker summary".into());
				}) {
				panic!("test bind-after-prepare hook failed: {error}");
			}
		}

		// Bind the freshly allocated worker ID under the task's generation fence *before* the
		// worker can be spawned. A requeue between prepare and bind therefore cannot leave an
		// untracked worker committing to a branch or reporting a completion.
		let subagent_id = launch.task_id;
		let outcome = if same_attempt_worker_bound(convoy_id, &task) {
			// A worker is already installed on this exact generation. The race loser must not
			// touch that worker's task or manufacture an escalation for a healthy assignment.
			BindOutcome::AlreadyBound
		} else {
			let mut bound = false;
			let binding =
				update_current_convoy_task(convoy_id, &task.id, task.attempt, |task| {
					if task.subagent_id.is_none() {
						task.subagent_id = Some(subagent_id);
						bound = true;
					}
				});
			match binding {
				Ok(_) if bound => BindOutcome::Bound,
				Ok(_) => BindOutcome::AlreadyBound,
				Err(error) => BindOutcome::Rejected(error.to_string()),
			}
		};
		match outcome {
			BindOutcome::Bound => {
				spawn_subagent(launch, env);
				launched.push(format!("{} → subagent #{subagent_id}", task.id));
			}
			BindOutcome::AlreadyBound => {
				let reason = "convoy task already has a worker for this attempt";
				// Never spawn an untracked worker: release the queued slot and publish the terminal
				// failure exactly once. No escalation and no mutation of the winning worker's task.
				let note = discard_unspawned_subagent(launch, reason);
				failures.push(format!("{}: {note}", task.id));
			}
			BindOutcome::Rejected(error) => {
				// Stale/missing bindings remain a checked, published failure.
				let note = discard_unspawned_subagent(launch, &error);
				let _ = record_escalation_checked(
					None,
					Some(convoy_id.to_string()),
					Some(task.id.clone()),
					task.attempt,
					None,
					format!("Failed to bind subagent for `{}`", task.id),
					note.clone(),
					vec![
						"Inspect the preserved worker branch/worktree, then re-dispatch the Convoy."
							.to_string(),
					],
				);
				failures.push(format!("{}: {note}", task.id));
			}
		}
	}

	let mut output = format!(
		"Dispatched {} background task(s) in `{convoy_id}`:\n{}",
		launched.len(),
		launched
			.iter()
			.map(|s| format!("  • {s}"))
			.collect::<Vec<_>>()
			.join("\n")
	);
	if !failures.is_empty() {
		output.push_str(&format!("\nLaunch failures:\n  {}", failures.join("\n  ")));
	}
	output.push_str(
		"\nWorker branches are committed automatically. Completed Convoy branches enter Refinery; use `swarm_orchestrate(action: 'show')` to inspect progress.",
	);
	Ok(output)
}

#[cfg(test)]
mod tests;
