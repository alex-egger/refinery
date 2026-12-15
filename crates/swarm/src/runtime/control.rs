//! Autonomous Convoy supervision with a durable pause flag.
//!
//! Pausing only affects automatic runtime advancement, but the flag itself is persisted in the
//! Convoy snapshot: a process-local-only pause would silently resume after a harness restart,
//! which is precisely what the operator asked to stop. The process-local control entry mirrors
//! the persisted flag and stays the linearization point for the synchronous claim and Refinery
//! admission gates; an absent entry is seeded from the snapshot.

use std::{
	collections::HashMap,
	sync::{Arc, LazyLock, Mutex},
};

use crate::convoy;
use refinery_base::Error;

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
	fn new(supervisor: ConvoySupervisorState) -> Self {
		Self {
			state: Mutex::new(ControlState {
				supervisor,
				automatic_refineries: 0,
			}),
			advance: Arc::new(tokio::sync::Mutex::new(())),
		}
	}
}

fn persisted_supervisor_state(convoy_id: &str) -> ConvoySupervisorState {
	if convoy::convoy_paused(convoy_id) {
		ConvoySupervisorState::Paused
	} else {
		ConvoySupervisorState::Running
	}
}

static CONTROLS: LazyLock<Mutex<HashMap<String, Arc<ConvoyControl>>>> =
	LazyLock::new(|| Mutex::new(HashMap::new()));

fn control_for(convoy_id: &str) -> Arc<ConvoyControl> {
	let mut controls = CONTROLS.lock().unwrap_or_else(|error| error.into_inner());
	Arc::clone(controls.entry(convoy_id.to_string()).or_insert_with(|| {
		Arc::new(ConvoyControl::new(persisted_supervisor_state(convoy_id)))
	}))
}

/// Pause new automatic claims and Refinery admissions, durably. Existing workers and admitted
/// Refinery batches are not cancelled or awaited.
///
/// The persisted flag is written while the linearization lock is held, so no claim can slip
/// between the durable write and the in-process gate. A failed write leaves the Convoy running
/// and returns the error rather than reporting a pause that would not survive a restart.
pub(crate) fn pause_convoy(convoy_id: &str) -> Result<ConvoySupervisorState, Error> {
	let control = control_for(convoy_id);
	let mut state = control
		.state
		.lock()
		.unwrap_or_else(|error| error.into_inner());
	convoy::set_convoy_paused(convoy_id, true)?;
	state.supervisor = ConvoySupervisorState::Paused;
	Ok(state.supervisor)
}

/// Mark a Convoy running without scanning or advancing it, clearing the durable pause flag. The
/// scheduler's public resume entry point follows this with targeted advancement.
pub(super) fn resume_convoy(convoy_id: &str) -> Result<ConvoySupervisorState, Error> {
	let control = control_for(convoy_id);
	let mut state = control
		.state
		.lock()
		.unwrap_or_else(|error| error.into_inner());
	convoy::set_convoy_paused(convoy_id, false)?;
	state.supervisor = ConvoySupervisorState::Running;
	Ok(state.supervisor)
}

/// Inspect supervision. A Convoy with no process-local entry reports its persisted flag, so a
/// restart cannot silently present a paused Convoy as running.
pub(crate) fn convoy_supervisor_status(convoy_id: &str) -> ConvoySupervisorState {
	let controls = CONTROLS.lock().unwrap_or_else(|error| error.into_inner());
	if let Some(control) = controls.get(convoy_id) {
		return control
			.state
			.lock()
			.unwrap_or_else(|error| error.into_inner())
			.supervisor;
	}
	drop(controls);
	persisted_supervisor_state(convoy_id)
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
mod tests;
