//! The checks that stop a worker before any Git or DAG side effect.
//!
//! Each returns the note to answer with, or `None` when the worker may keep going. Their order
//! in the caller is load-bearing: an escalation this exact worker raised outranks a later
//! cancellation, a cancellation outranks staleness, and staleness outranks a `blocked` report.

use crate::swarm::{
	convoy::{
		ConvoyAssignment, ConvoyTaskStatus, current_assignment_task, list_escalations,
		record_assignment_escalation, update_current_assignment_task,
	},
	delegate::WorkerOutcome,
	worker_result::{WorkerResultStatus, parse_structured_worker_result},
	worktree::TaskWorktree,
};

/// Where a worker's Git state lives, as a report names it.
struct WorkerGit {
	branch: Option<String>,
	path: String,
}

impl WorkerGit {
	fn of(worktree: Option<&TaskWorktree>) -> Self {
		Self {
			branch: worktree.map(|wt| wt.branch.clone()),
			path: worktree
				.map(|wt| wt.worktree_crate_root.display().to_string())
				.unwrap_or_else(|| "unrecorded worktree".to_string()),
		}
	}

	fn branch_label(&self) -> &str {
		self.branch.as_deref().unwrap_or("(no branch)")
	}
}

/// An escalation raised by this exact worker is still awaiting a decision: keep its branch,
/// worktree, and `Escalated` status untouched regardless of the outcome reported afterwards.
pub(super) fn unresolved_escalation(
	subagent_id: usize,
	assignment: Option<&ConvoyAssignment>,
	worktree: Option<&TaskWorktree>,
) -> Option<String> {
	let assignment = assignment?;
	let escalation_id = unresolved_escalation_for_worker(assignment, subagent_id)?;
	let git = WorkerGit::of(worktree);
	let branch = git.branch_label();
	let path = git.path.as_str();
	Some(format!(
		"[git: unresolved escalation #{escalation_id} for worker #{subagent_id}; `{branch}` and `{path}` preserved; Convoy task left escalated; no commit, status change, dispatch, Refinery, or duplicate escalation]"
	))
}

/// Explicit typed cancellation is handled before any Git or DAG side effect.
pub(super) fn cancelled(
	subagent_id: usize,
	assignment: Option<&ConvoyAssignment>,
	worktree: Option<&TaskWorktree>,
	outcome: &WorkerOutcome,
) -> Option<String> {
	let WorkerOutcome::Cancelled = outcome else {
		return None;
	};
	let stale_note = note_cancelled_convoy_task(subagent_id, assignment);
	let git = WorkerGit::of(worktree);
	let branch = git.branch_label();
	let path = git.path.as_str();
	Some(format!(
		"{}[git: worker cancelled; `{branch}` and `{path}` preserved; Convoy task left pending]",
		stale_note.unwrap_or_default()
	))
}

/// Refuse a superseded generation before committing or touching Convoy state. Standalone
/// delegation has no assignment and keeps its previous behavior.
pub(super) fn stale(
	subagent_id: usize,
	assignment: Option<&ConvoyAssignment>,
) -> Option<String> {
	let assignment = assignment?;
	let reason = current_assignment_task(assignment, subagent_id).err()?;
	Some(format!(
		"[git: ignored stale worker #{subagent_id} ({reason}); no commit, escalation, Refinery, or dispatch performed]"
	))
}

/// A worker that explicitly reports `status: blocked` is a decision point, not a completion.
/// Handled after the escalation/staleness guards but before any Git or DAG side effect.
pub(super) fn blocked(
	subagent_id: usize,
	assignment: Option<&ConvoyAssignment>,
	worktree: Option<&TaskWorktree>,
	outcome: &WorkerOutcome,
) -> Option<String> {
	let assignment = assignment?;
	let WorkerOutcome::Completed(raw) = outcome else {
		return None;
	};
	let structured = parse_structured_worker_result(raw);
	if structured.status != WorkerResultStatus::Blocked {
		return None;
	}
	let git = WorkerGit::of(worktree);
	let branch = git.branch_label();
	let path = git.path.as_str();
	let details = structured.artifact_summary();
	let escalation_note = match record_assignment_escalation(
		assignment,
		subagent_id,
		git.branch.clone(),
		format!("Worker #{subagent_id} reported blocked"),
		details,
		vec![format!(
			"Inspect `{path}` and resolve the escalation before Refinery."
		)],
	) {
		Ok(record) => format!("escalation #{} recorded", record.id),
		Err(reason) => format!("escalation not recorded ({reason})"),
	};
	Some(format!(
		"[git: worker #{subagent_id} reported blocked (status: blocked); {escalation_note}; `{branch}` and `{path}` preserved; no commit, WorkerReport, Refinery, or dispatch]"
	))
}

/// Leave a cancelled Convoy task pending with an inspection note, only for the current worker.
///
/// No escalation, auto-Refinery, commit, worktree removal, or next-wave dispatch is performed:
/// cancellation is not a successful terminal state and the worker's Git state is preserved.
fn note_cancelled_convoy_task(
	subagent_id: usize,
	assignment: Option<&ConvoyAssignment>,
) -> Option<String> {
	let assignment = assignment?;
	match update_current_assignment_task(assignment, subagent_id, |task| {
		task.status = ConvoyTaskStatus::Pending;
		task.subagent_id = None;
		task.artifact_summary = Some(format!(
			"Subagent #{subagent_id} was cancelled; worker branch and worktree were preserved for inspection."
		));
	}) {
		Ok(_) => None,
		Err(reason) => Some(format!(
			"[git: cancelled worker #{subagent_id} was stale ({reason}); Convoy task untouched]"
		)),
	}
}

/// Id of an unresolved escalation bound to this worker generation, if one exists.
///
/// `escalate_blocker` already halts the turn and leaves the Convoy task `Escalated`. Any later
/// callback from the same worker must therefore preserve that state (and its Git artifacts)
/// instead of committing, dispatching, refining, or recording a duplicate escalation. Records
/// written before generations were recorded (attempt 0) only count while still `Escalated`.
fn unresolved_escalation_for_worker(
	assignment: &ConvoyAssignment,
	subagent_id: usize,
) -> Option<usize> {
	let task = current_assignment_task(assignment, subagent_id).ok()?;
	if task.status != ConvoyTaskStatus::Escalated {
		return None;
	}
	list_escalations(true)
		.into_iter()
		.find(|record| {
			record.subagent_id == Some(subagent_id)
				&& record.convoy_id.as_deref() == Some(assignment.convoy_id.as_str())
				&& record.convoy_task_id.as_deref() == Some(assignment.task_id.as_str())
				&& (record.attempt == task.attempt || record.attempt == 0)
		})
		.map(|record| record.id)
}
