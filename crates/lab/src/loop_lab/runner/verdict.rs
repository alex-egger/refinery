//! Judging one trial: every reason it failed, whether it counts as verified, and the status that
//! names the failure.

use super::{AgentExecution, CommandEvidence};
use crate::loop_lab::{
	fixture::FixtureObservation,
	model::{MAX_TEXT_CHARS, bounded_text},
};

/// The acceptance evidence a trial is judged from: the test the agent was shown and the one it
/// was not, each before the patch and after it.
pub(super) struct Acceptance {
	pub(super) initial: CommandEvidence,
	pub(super) final_acceptance: CommandEvidence,
	pub(super) held_out_initial: CommandEvidence,
	pub(super) held_out_final: CommandEvidence,
}

/// The verdict on one trial.
pub(super) struct Verdict {
	pub(super) verified: bool,
	pub(super) status: &'static str,
	pub(super) failure_reasons: Vec<String>,
}

/// Judge a trial from what it produced. It is verified only when the fixture started broken on
/// both tests, the agent ran to completion inside its scope, and both tests passed afterwards.
///
/// The held-out half is what keeps the first half honest: a candidate that satisfies the test it
/// was shown and nothing else passes the shown test and fails the held-out one.
pub(super) fn judge(
	acceptance: &Acceptance,
	observed: &FixtureObservation,
	agent_execution: Option<&AgentExecution>,
	initial_observed: bool,
	held_out_initial_observed: bool,
	should_run_agent: bool,
) -> Verdict {
	let mut failure_reasons = Vec::new();
	if !initial_observed {
		failure_reasons
			.push("initial acceptance timed out or did not return an exit code".to_string());
	} else if acceptance.initial.passed {
		failure_reasons.push("invalid fixture: initial acceptance already passed".to_string());
	}
	if !held_out_initial_observed {
		failure_reasons
			.push("held-out acceptance timed out or did not return an exit code".to_string());
	} else if acceptance.held_out_initial.passed {
		failure_reasons
			.push("invalid fixture: held-out acceptance already passed".to_string());
	}
	if let Some(execution) = agent_execution {
		if execution.timed_out {
			failure_reasons.push("agent subprocess timed out".to_string());
		}
		if execution.exit_code != Some(0) {
			failure_reasons.push(format!(
				"agent subprocess exit code: {:?}",
				execution.exit_code
			));
		}
		if !execution.telemetry.completed() {
			failure_reasons.push("agent did not report structured completion".to_string());
		}
		if let Some(error) = &execution.telemetry.error {
			failure_reasons.push(format!("agent error: {error}"));
		}
		if execution.logs_truncated {
			failure_reasons.push("agent logs exceeded the bounded artifact limit".to_string());
		}
	} else if should_run_agent {
		failure_reasons.push("agent execution was not observed".to_string());
	}
	if !observed.scope_passed {
		failure_reasons.push(format!(
			"off-scope changes: {}",
			observed.off_scope_files.join(", ")
		));
	}
	failure_reasons.extend(observed.unsafe_changes.clone());
	if should_run_agent && observed.changed_files.is_empty() {
		failure_reasons.push("agent produced no source changes".to_string());
	}
	if acceptance.final_acceptance.timed_out {
		failure_reasons.push("final acceptance timed out".to_string());
	} else if !acceptance.final_acceptance.passed {
		failure_reasons.push("final acceptance did not pass".to_string());
	}
	if acceptance.held_out_final.timed_out {
		failure_reasons.push("held-out acceptance timed out".to_string());
	} else if !acceptance.held_out_final.passed {
		failure_reasons.push("held-out acceptance did not pass".to_string());
	}
	if acceptance.initial.truncated
		|| acceptance.final_acceptance.truncated
		|| acceptance.held_out_initial.truncated
		|| acceptance.held_out_final.truncated
	{
		failure_reasons
			.push("acceptance logs exceeded the bounded artifact limit".to_string());
	}

	let agent_completed = agent_execution.is_some_and(|execution| {
		execution.exit_code == Some(0)
			&& !execution.timed_out
			&& execution.telemetry.completed()
	});
	// A trial the harness could not run is not a trial the model failed: a subprocess the
	// parent had to kill, one that never started, or one that died before answering anything
	// is infrastructure, and it carries its own verdict so it is never counted against a
	// candidate.
	let infrastructure = agent_execution.is_some_and(|execution| {
		execution.timed_out
			|| execution.exit_code.is_none()
			|| (execution.telemetry.turns_used == 0 && !execution.telemetry.completed())
	});
	failure_reasons.extend(observed.snapshot_errors.iter().cloned());
	if observed.patch_truncated {
		failure_reasons.push("patch artifact was truncated".to_string());
	}

	// A reason is bounded evidence, not a reason to lose the run: a long agent error or a long
	// path list is cut to what the report schema accepts, so every other trial's evidence
	// survives it.
	let failure_reasons: Vec<String> = failure_reasons
		.into_iter()
		.map(|reason| bounded_text(&reason, MAX_TEXT_CHARS, false))
		.collect();

	let fixture_was_broken = initial_observed
		&& !acceptance.initial.passed
		&& held_out_initial_observed
		&& !acceptance.held_out_initial.passed;
	let verified = fixture_was_broken
		&& acceptance.final_acceptance.passed
		&& acceptance.held_out_final.passed
		&& observed.scope_passed
		&& observed.unsafe_changes.is_empty()
		&& !observed.changed_files.is_empty()
		&& observed.snapshot_errors.is_empty()
		&& !observed.patch_truncated
		&& agent_completed;
	let status = if verified {
		"verified"
	} else if !fixture_was_broken {
		"invalid_fixture"
	} else if !observed.scope_passed {
		"scope_violation"
	} else if infrastructure {
		"infrastructure"
	} else if !agent_completed {
		"agent_failed"
	} else {
		"unverified"
	};

	Verdict {
		verified,
		status,
		failure_reasons,
	}
}
