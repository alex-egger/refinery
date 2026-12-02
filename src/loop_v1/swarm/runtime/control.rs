//! Process-local autonomous Convoy supervision.
//!
//! This module deliberately has no persistence or Convoy-store dependencies. An absent entry is
//! running for backward compatibility; pausing only affects automatic runtime advancement.

use std::{
	collections::HashMap,
	sync::{Arc, LazyLock, Mutex},
};

/// Whether automatic advancement is enabled for one Convoy in this process.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum ConvoySupervisorState {
	#[default]
	Running,
	Paused,
}

impl ConvoySupervisorState {
	pub(crate) fn as_str(self) -> &'static str {
		match self {
			Self::Running => "running",
			Self::Paused => "paused",
		}
	}

	pub(crate) fn is_running(self) -> bool {
		matches!(self, Self::Running)
	}
}

#[derive(Default)]
struct ControlState {
	supervisor: ConvoySupervisorState,
	automatic_refineries: usize,
}

/// Lock ownership and live state for one Convoy. The synchronous state lock is never held across
/// an await; the async lock serializes complete automatic advancement operations.
pub(super) struct ConvoyControl {
	state: Mutex<ControlState>,
	advance: Arc<tokio::sync::Mutex<()>>,
}

impl ConvoyControl {
	fn new() -> Self {
		Self {
			state: Mutex::new(ControlState::default()),
			advance: Arc::new(tokio::sync::Mutex::new(())),
		}
	}
}

static CONTROLS: LazyLock<Mutex<HashMap<String, Arc<ConvoyControl>>>> =
	LazyLock::new(|| Mutex::new(HashMap::new()));

fn control_for(convoy_id: &str) -> Arc<ConvoyControl> {
	let mut controls = CONTROLS.lock().unwrap_or_else(|error| error.into_inner());
	Arc::clone(
		controls
			.entry(convoy_id.to_string())
			.or_insert_with(|| Arc::new(ConvoyControl::new())),
	)
}

/// Pause new automatic claims and Refinery admissions. Existing workers and admitted Refinery
/// batches are not cancelled or awaited.
#[allow(dead_code)] // Consumed by the next control-plane wave.
pub(crate) fn pause_convoy(convoy_id: &str) -> ConvoySupervisorState {
	let control = control_for(convoy_id);
	let mut state = control
		.state
		.lock()
		.unwrap_or_else(|error| error.into_inner());
	state.supervisor = ConvoySupervisorState::Paused;
	state.supervisor
}

/// Mark a Convoy running without scanning or advancing it. The scheduler's public resume entry
/// point follows this with targeted advancement; manual dispatch uses this lightweight operation.
pub(super) fn resume_convoy(convoy_id: &str) -> ConvoySupervisorState {
	let control = control_for(convoy_id);
	let mut state = control
		.state
		.lock()
		.unwrap_or_else(|error| error.into_inner());
	state.supervisor = ConvoySupervisorState::Running;
	state.supervisor
}

/// Inspect process-local supervision. Unknown Convoys intentionally default to running.
#[allow(dead_code)] // Consumed by the next control-plane wave.
pub(crate) fn convoy_supervisor_status(convoy_id: &str) -> ConvoySupervisorState {
	let controls = CONTROLS.lock().unwrap_or_else(|error| error.into_inner());
	controls
		.get(convoy_id)
		.map(|control| {
			control
				.state
				.lock()
				.unwrap_or_else(|error| error.into_inner())
				.supervisor
		})
		.unwrap_or_default()
}

pub(super) fn advancement_lock(convoy_id: &str) -> Arc<tokio::sync::Mutex<()>> {
	Arc::clone(&control_for(convoy_id).advance)
}

pub(super) fn is_running(convoy_id: &str) -> bool {
	let control = control_for(convoy_id);
	control
		.state
		.lock()
		.unwrap_or_else(|error| error.into_inner())
		.supervisor
		.is_running()
}

/// Run the synchronous claim while holding the same per-Convoy state lock used by `pause`.
///
/// Consequently either the claim is linearized before pause returns, or it observes `Paused` and
/// does not touch the Convoy store. The guard is released before worker preparation or spawning.
pub(super) fn claim_automatic<T, E>(
	convoy_id: &str,
	claim: impl FnOnce() -> Result<T, E>,
) -> Result<Option<T>, E> {
	let control = control_for(convoy_id);
	let state = control
		.state
		.lock()
		.unwrap_or_else(|error| error.into_inner());
	if !state.supervisor.is_running() {
		return Ok(None);
	}
	claim().map(Some)
}

/// Admission token for an automatic Refinery batch. Admission is the start linearization point:
/// once admitted, a batch is allowed to finish even if the Convoy is subsequently paused.
pub(super) struct AutomaticRefineryStart {
	control: Arc<ConvoyControl>,
}

impl Drop for AutomaticRefineryStart {
	fn drop(&mut self) {
		let mut state = self
			.control
			.state
			.lock()
			.unwrap_or_else(|error| error.into_inner());
		state.automatic_refineries = state.automatic_refineries.saturating_sub(1);
	}
}

pub(super) fn begin_automatic_refinery(convoy_id: &str) -> Option<AutomaticRefineryStart> {
	let control = control_for(convoy_id);
	let mut state = control
		.state
		.lock()
		.unwrap_or_else(|error| error.into_inner());
	if !state.supervisor.is_running() {
		return None;
	}
	state.automatic_refineries = state.automatic_refineries.saturating_add(1);
	drop(state);
	Some(AutomaticRefineryStart { control })
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn absent_state_is_running_and_pause_resume_status_is_per_convoy() {
		let first = "supervisor-test-default-first";
		let second = "supervisor-test-default-second";
		assert_eq!(
			convoy_supervisor_status(first),
			ConvoySupervisorState::Running
		);
		assert_eq!(
			convoy_supervisor_status(second),
			ConvoySupervisorState::Running
		);

		assert_eq!(pause_convoy(first), ConvoySupervisorState::Paused);
		assert_eq!(
			convoy_supervisor_status(first),
			ConvoySupervisorState::Paused
		);
		assert_eq!(
			convoy_supervisor_status(second),
			ConvoySupervisorState::Running
		);

		assert_eq!(resume_convoy(first), ConvoySupervisorState::Running);
		assert_eq!(
			convoy_supervisor_status(first),
			ConvoySupervisorState::Running
		);
	}

	#[test]
	fn paused_automatic_claim_and_refinery_admission_are_rejected() {
		let id = "supervisor-test-paused-gates";
		pause_convoy(id);
		let claimed = claim_automatic(id, || -> Result<(), String> {
			panic!("a paused automatic claim must not call the Convoy store")
		})
		.expect("paused claim is not an error");
		assert!(claimed.is_none());
		assert!(begin_automatic_refinery(id).is_none());

		resume_convoy(id);
		let admitted = begin_automatic_refinery(id).expect("running Refinery admission");
		pause_convoy(id);
		drop(admitted);
		assert!(begin_automatic_refinery(id).is_none());
		resume_convoy(id);
	}

	#[tokio::test]
	async fn advancement_lock_is_per_convoy_and_exclusive() {
		let first = advancement_lock("supervisor-test-lock-first");
		let second = advancement_lock("supervisor-test-lock-second");
		let _first_guard = first.lock().await;
		assert!(first.try_lock().is_err());
		assert!(second.try_lock().is_ok());
	}
}
