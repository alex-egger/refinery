//! Serialized automatic advancement for individual Convoys.
//!
//! Existing completion and Refinery events remain the triggers. This module only admits those
//! triggers through supervisor state and excludes concurrent automatic operations per Convoy.

use crate::loop_v1::{
	dotenv::Env,
	swarm::{refinery::RefineryOutcome, swarm_config_snapshot},
};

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
) -> Result<Option<String>, String> {
	let advancement = control::advancement_lock(convoy_id);
	let _guard = advancement.lock().await;
	// Admission happens after the await, inside the synchronous claim gate. A pause that won the
	// state race while this operation was queued therefore cannot be bypassed.
	dispatch_ready_wave_automatic(env, convoy_id)
}

/// Run the existing committed-completion Refinery trigger under per-Convoy serialization.
/// `Ok(None)` means the Convoy was paused before Refinery admission.
pub(crate) async fn automatic_refinery_after_completion(
	env: &Env,
	convoy_id: &str,
) -> Result<Option<RefineryOutcome>, String> {
	let advancement = control::advancement_lock(convoy_id);
	let _guard = advancement.lock().await;
	let Some(_start) = control::begin_automatic_refinery(convoy_id) else {
		return Ok(None);
	};

	let result = run_refinery_and_update(convoy_id, true, RefineryTrigger::Automatic).await?;
	if result.dispatch_ready {
		// Re-enter the synchronous running gate even when this operation admitted Refinery before a
		// pause. An admitted batch may finish, but it must not advance a newly paused Convoy.
		let _ = dispatch_ready_wave_automatic(env, convoy_id)?;
	}
	Ok(Some(result.outcome))
}

fn paused_report(convoy_id: &str) -> String {
	format!("Convoy `{convoy_id}` supervisor is paused; automatic advancement was skipped.")
}

/// Resume one Convoy and drive only its currently ready Refinery candidates and pending work.
/// There is deliberately no process-startup or all-Convoy scan.
#[allow(dead_code)] // Consumed by the next control-plane wave.
pub(crate) async fn resume_convoy(env: &Env, convoy_id: &str) -> Result<String, String> {
	control::resume_convoy(convoy_id);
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

	match dispatch_ready_wave_automatic(env, convoy_id)? {
		Some(report) => reports.push(report),
		None => reports.push(paused_report(convoy_id)),
	}
	Ok(reports.join("\n"))
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::loop_v1::dotenv::Env;

	fn test_env() -> Env {
		Env::from_toml_str("personal = \"sk-test\"\nor_url = \"https://example.test/v1\"")
			.expect("minimal env")
	}

	#[tokio::test]
	async fn paused_automatic_refinery_does_not_touch_git_or_the_convoy_store() {
		let id = "supervisor-test-paused-refinery";
		control::pause_convoy(id);
		let outcome = automatic_refinery_after_completion(&test_env(), id)
			.await
			.expect("pause is not a Refinery error");
		assert!(outcome.is_none());
		assert_eq!(
			control::convoy_supervisor_status(id),
			control::ConvoySupervisorState::Paused
		);
		control::resume_convoy(id);
	}
}
