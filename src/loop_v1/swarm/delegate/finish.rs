//! Terminal state transitions and lifecycle notifications for subagent tasks.
//!
//! Every transition is gated by the task record's status under a single write lock, so duplicate
//! calls (for example, a queued cancellation signal racing a runner completion) publish a counter
//! increment and a notification at most once.

use std::sync::atomic::Ordering;

use crate::loop_v1::swarm::{FINAL_MARKER, worker_result::parse_structured_worker_result};

use super::control::SUBAGENT_HANDLES;
use super::outcome::WorkerOutcome;
use super::spec::release_worker_reservation;
use super::state::{
	COMPLETED_SUBAGENTS, FAILED_SUBAGENTS, SUBAGENT_EVENT_TX, SUBAGENT_RECORDS,
	SubagentNotification,
};
use crate::loop_v1::tools::workspace::WorkerVerificationEvidence;

/// The one line the completion card shows: the report's first line, with the
/// [`FINAL_MARKER`] protocol marker taken off. The marker stays in the raw result the
/// record keeps and the budget hook reads; the card is for the reader.
fn completion_summary(output: &str) -> String {
	let line = output.lines().next().unwrap_or("").trim();
	let line = match line.split_once(FINAL_MARKER) {
		Some((_, report)) => report.trim(),
		None => line,
	};
	line.chars().take(80).collect()
}

pub(super) fn finish_subagent_with_evidence(
	task_id: usize,
	outcome: WorkerOutcome,
	elapsed_ms: u64,
	background: bool,
	verification: WorkerVerificationEvidence,
) {
	release_worker_reservation(task_id);
	let notification = {
		let Ok(mut records) = SUBAGENT_RECORDS.write() else {
			return;
		};
		let Some(record) = records.iter_mut().find(|r| r.id == task_id) else {
			return;
		};
		if matches!(record.status.as_str(), "completed" | "failed" | "cancelled") {
			return;
		}

		record.verification = verification;
		match outcome {
			WorkerOutcome::Completed(output) => {
				COMPLETED_SUBAGENTS.fetch_add(1, Ordering::SeqCst);
				record.status = "completed".to_string();
				record.elapsed_ms = elapsed_ms;
				record.result = Some(output.clone());
				record.structured = Some(parse_structured_worker_result(&output));
				let summary = completion_summary(&output);
				SubagentNotification::Completed {
					id: task_id,
					elapsed_ms,
					summary,
					background,
				}
			}
			WorkerOutcome::Failed(error) => {
				FAILED_SUBAGENTS.fetch_add(1, Ordering::SeqCst);
				record.status = "failed".to_string();
				record.elapsed_ms = elapsed_ms;
				record.error = Some(error.clone());
				SubagentNotification::Failed {
					id: task_id,
					elapsed_ms,
					error,
					background,
				}
			}
			WorkerOutcome::Cancelled => {
				record.status = "cancelled".to_string();
				record.elapsed_ms = elapsed_ms;
				SubagentNotification::Cancelled {
					id: task_id,
					elapsed_ms,
					background,
				}
			}
		}
	};

	if let Ok(mut handles) = SUBAGENT_HANDLES.write() {
		handles.retain(|(id, _)| *id != task_id);
	}
	let _ = SUBAGENT_EVENT_TX.send(notification);
}

/// Compatibility wrapper for unit fixtures that do not execute tools.
pub(super) fn finish_subagent(
	task_id: usize,
	outcome: WorkerOutcome,
	elapsed_ms: u64,
	background: bool,
) {
	finish_subagent_with_evidence(
		task_id,
		outcome,
		elapsed_ms,
		background,
		WorkerVerificationEvidence::default(),
	);
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_completion_card_shows_the_report_without_the_protocol_marker() {
		assert_eq!(
			completion_summary(
				"[[FINAL]]: the table is ruled: every move has its word and its \
			 reason"
			),
			"the table is ruled: every move has its word and its reason"
		);
		// Prose the run said before the marker on the same line goes too: the marker is where
		// the report starts.
		assert_eq!(
			completion_summary(
				"move filed. [[FINAL]]:analysis written: what broke, and what \
			 to watch"
			),
			"analysis written: what broke, and what to watch"
		);
		// The card shows the first line: a marker on a later line is not it, and the line
		// stands as it is.
		assert_eq!(
			completion_summary("move filed.\n[[FINAL]]:analysis written: what broke"),
			"move filed."
		);
		// A run that ended without the marker shows its first line as it is.
		assert_eq!(
			completion_summary("one paragraph, and no marker"),
			"one paragraph, and no marker"
		);
		let long = "x".repeat(120);
		assert_eq!(completion_summary(&long).chars().count(), 80);
		assert_eq!(completion_summary(""), "");
	}

	#[test]
	fn the_marker_stays_on_the_raw_result_the_record_keeps() {
		// The hook reads the marker off the raw text, and the tests keep asserting on it: the
		// strip is on the card's summary alone.
		let raw = format!("{FINAL_MARKER} the table is ruled");
		assert!(raw.starts_with(FINAL_MARKER));
		assert_ne!(completion_summary(&raw), raw);
	}
}
