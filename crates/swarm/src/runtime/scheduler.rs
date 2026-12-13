//! Serialized automatic advancement for individual Convoys.
//!
//! Existing completion and Refinery events remain the triggers. This module only admits those
//! triggers through supervisor state and excludes concurrent automatic operations per Convoy.

use crate::refinery::RefineryOutcome;
use refinery_base::Error;
use refinery_base::dotenv::Env;
use refinery_base::swarm_config_snapshot;

use super::{
	control,
	dispatch::dispatch_ready_wave_automatic,
	refinery::RefineryTrigger,
	refinery::{
		has_automatic_refinery_candidates, has_manual_landing_candidates,
		run_refinery_and_update,
	},
};

/// Serialize an automatic next-wave dispatch with completion/Refinery advancement for this Convoy.
pub(crate) async fn automatic_dispatch(
	env: &Env,
	convoy_id: &str,
) -> Result<Option<String>, Error> {
	let advancement = control::advancement_lock(convoy_id);
	let _guard = advancement.lock().await;
	// Admission happens after the await, inside the synchronous claim gate. A pause that won the
	// state race while this operation was queued therefore cannot be bypassed.
	dispatch_ready_wave_automatic(env, convoy_id).await
}

/// Run the existing committed-completion Refinery trigger under per-Convoy serialization.
/// `Ok(None)` means the Convoy was paused before Refinery admission.
pub(crate) async fn automatic_refinery_after_completion(
	env: &Env,
	convoy_id: &str,
) -> Result<Option<RefineryOutcome>, Error> {
	let advancement = control::advancement_lock(convoy_id);
	let _guard = advancement.lock().await;
	let Some(_start) = control::begin_automatic_refinery(convoy_id) else {
		return Ok(None);
	};

	let result = run_refinery_and_update(convoy_id, true, RefineryTrigger::Automatic).await?;
	if result.dispatch_ready {
		// Re-enter the synchronous running gate even when this operation admitted Refinery before a
		// pause. An admitted batch may finish, but it must not advance a newly paused Convoy.
		let _ = dispatch_ready_wave_automatic(env, convoy_id).await?;
	}
	Ok(Some(result.outcome))
}

fn paused_report(convoy_id: &str) -> String {
	format!("Convoy `{convoy_id}` supervisor is paused; automatic advancement was skipped.")
}

/// Resume one Convoy and drive only its currently ready Refinery candidates and pending work.
/// There is deliberately no process-startup or all-Convoy scan.
pub(crate) async fn resume_convoy(env: &Env, convoy_id: &str) -> Result<String, Error> {
	control::resume_convoy(convoy_id)?;
	let advancement = control::advancement_lock(convoy_id);
	let _guard = advancement.lock().await;
	if !control::is_running(convoy_id) {
		return Ok(paused_report(convoy_id));
	}

	let mut reports = vec![format!(
		"Convoy `{convoy_id}` supervisor is {}.",
		control::ConvoySupervisorState::Running.as_str()
	)];
	if swarm_config_snapshot().auto_refinery && has_automatic_refinery_candidates(convoy_id) {
		let Some(_start) = control::begin_automatic_refinery(convoy_id) else {
			return Ok(paused_report(convoy_id));
		};
		let result =
			run_refinery_and_update(convoy_id, true, RefineryTrigger::Automatic).await?;
		reports.push(format!("[refinery: {}]", result.outcome.summary));
		// Resume is an explicit catch-up request: unlike a completion callback, it also checks for
		// independent pending work when a Refinery batch did not merge or requeue anything.
	}
	if has_manual_landing_candidates(convoy_id) {
		reports.push(format!(
			"[refinery: manual landing approval pending; run `/refinery {convoy_id}`]"
		));
	}

	match dispatch_ready_wave_automatic(env, convoy_id).await? {
		Some(report) => reports.push(report),
		None => reports.push(paused_report(convoy_id)),
	}
	Ok(reports.join("\n"))
}

#[cfg(test)]
mod tests;
