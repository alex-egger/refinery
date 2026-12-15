//! Cancellation and steering control for active or queued subagents.
//!
//! Control functions only signal workers. They never decrement live counters, mark records, or emit
//! terminal notifications: the runner owns each terminal transition exactly once, which keeps
//! repeated/idempotent cancellation signals free of underflow and duplicate wakeups.

use std::sync::RwLock;

use refinery_base::Error;
use tokio::sync::{mpsc, watch};

pub(super) struct SubagentControlHandle {
	pub(super) cancel_tx: watch::Sender<bool>,
	pub(super) steer_tx: mpsc::UnboundedSender<String>,
}

pub(super) static SUBAGENT_HANDLES: RwLock<Vec<(usize, SubagentControlHandle)>> =
	RwLock::new(Vec::new());

/// Send an asynchronous, idempotent cancellation signal to an active or queued subagent by task ID.
///
/// Returns whether a live worker was signalled. Calling this repeatedly is harmless; the worker's
/// runner publishes the terminal transition once.
pub fn cancel_subagent(task_id: usize) -> bool {
	let Ok(handles) = SUBAGENT_HANDLES.read() else {
		return false;
	};
	let Some((_, handle)) = handles.iter().find(|(id, _)| *id == task_id) else {
		return false;
	};
	// `send_replace` succeeds even when the receiver has already gone away, and repeated signals
	// cannot cause counter underflow or duplicate notifications on their own.
	let _ = handle.cancel_tx.send_replace(true);
	true
}

/// Send idempotent cancellation signals to all currently executing and queued subagents.
///
/// Returns the number of distinct live workers signalled.
pub fn cancel_all_subagents() -> usize {
	let Ok(handles) = SUBAGENT_HANDLES.read() else {
		return 0;
	};
	let mut count = 0;
	for (_, handle) in handles.iter() {
		let _ = handle.cancel_tx.send_replace(true);
		count += 1;
	}
	count
}

/// Send a live steering directive to an active or queued subagent task.
pub fn steer_subagent(task_id: usize, directive: &str) -> Result<String, Error> {
	let trimmed = directive.trim();
	if trimmed.is_empty() {
		return Err("steering directive cannot be empty".into());
	}

	if let Ok(handles) = SUBAGENT_HANDLES.read()
		&& let Some((_, h)) = handles.iter().find(|(id, _)| *id == task_id)
	{
		let _ = h.steer_tx.send(trimmed.to_string());
		if let Ok(mut records) = super::state::SUBAGENT_RECORDS.write()
			&& let Some(r) = records.iter_mut().find(|r| r.id == task_id)
		{
			r.steering_notes.push(trimmed.to_string());
		}
		let _ = super::state::SUBAGENT_EVENT_TX.send(
			super::state::SubagentNotification::Steered {
				id: task_id,
				directive: trimmed.to_string(),
			},
		);
		return Ok(format!("steered active subagent task #{task_id}"));
	}

	if let Ok(records) = super::state::SUBAGENT_RECORDS.read()
		&& let Some(r) = records.iter().find(|r| r.id == task_id)
	{
		return Err(format!(
			"subagent task #{task_id} is already in '{}' state and cannot be steered",
			r.status
		)
		.into());
	}

	Err(format!("subagent task #{task_id} not found").into())
}
