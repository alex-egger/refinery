//! Delegated-worker completion and Git-native commit lifecycle.
//!
//! Every Convoy side effect below is fenced by the assignment's `attempt` and subagent ID. A late
//! callback from a superseded worker is reported as stale without mutating task state, recording
//! an escalation, dispatching another wave, or entering Refinery.

use crate::loop_v1::{
	dotenv::Env,
	swarm::{
		contract::{EvidenceKind, EvidenceReceipt},
		convoy::{
			ConvoyAssignment, ConvoyTaskStatus, current_assignment_task, get_convoy,
			list_escalations, record_assignment_escalation, update_current_assignment_task,
		},
		swarm_config_snapshot,
		worker_result::{
			WorkerResultStatus, artifact_summary_for_raw, artifact_summary_with_diff,
			parse_structured_worker_result,
		},
		worktree::{
			TaskWorktree, WorktreeCommitOutcome, commit_worktree_changes, remove_task_worktree,
		},
	},
	tools::{
		delegate::WorkerOutcome,
		workspace::{WORKSPACE_ROOT, workspace_root},
	},
};

use super::scheduler::{automatic_dispatch, automatic_refinery_after_completion};

fn path_in_scope(changed_repo_path: &str, touch_paths: &[String]) -> bool {
	crate::loop_v1::swarm::worktree::path_in_scope(
		&workspace_root(),
		changed_repo_path,
		touch_paths,
	)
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

/// Finish a delegated worker outside its task-local workspace, commit its Git branch, and advance Convoy state.
pub(crate) async fn finish_delegated_worker(
	subagent_id: usize,
	assignment: Option<ConvoyAssignment>,
	worktree: Option<TaskWorktree>,
	outcome: WorkerOutcome,
	env: &Env,
) -> String {
	// An escalation raised by this exact worker is still awaiting a decision: keep its branch,
	// worktree, and `Escalated` status untouched regardless of the outcome reported afterwards.
	if let Some(assignment) = &assignment
		&& let Some(escalation_id) = unresolved_escalation_for_worker(assignment, subagent_id)
	{
		let branch = worktree
			.as_ref()
			.map(|wt| wt.branch.clone())
			.unwrap_or_else(|| "(no branch)".to_string());
		let worktree_path = worktree
			.as_ref()
			.map(|wt| wt.worktree_crate_root.display().to_string())
			.unwrap_or_else(|| "unrecorded worktree".to_string());
		return format!(
			"[git: unresolved escalation #{escalation_id} for worker #{subagent_id}; `{branch}` and `{worktree_path}` preserved; Convoy task left escalated; no commit, status change, dispatch, Refinery, or duplicate escalation]"
		);
	}

	// Explicit typed cancellation is handled before any Git or DAG side effect.
	if let WorkerOutcome::Cancelled = &outcome {
		let stale_note = note_cancelled_convoy_task(subagent_id, assignment.as_ref());
		let branch = worktree
			.as_ref()
			.map(|wt| wt.branch.clone())
			.unwrap_or_else(|| "(no branch)".to_string());
		let worktree_path = worktree
			.as_ref()
			.map(|wt| wt.worktree_crate_root.display().to_string())
			.unwrap_or_else(|| "unrecorded worktree".to_string());
		return format!(
			"{}[git: worker cancelled; `{branch}` and `{worktree_path}` preserved; Convoy task left pending]",
			stale_note.unwrap_or_default()
		);
	}

	// Refuse a superseded generation before committing or touching Convoy state. Standalone
	// delegation has no assignment and keeps its previous behavior.
	if let Some(assignment) = &assignment
		&& let Err(reason) = current_assignment_task(assignment, subagent_id)
	{
		return format!(
			"[git: ignored stale worker #{subagent_id} ({reason}); no commit, escalation, Refinery, or dispatch performed]"
		);
	}

	// A worker that explicitly reports `status: blocked` is a decision point, not a completion.
	// Handle it after the escalation/staleness guards but before any Git or DAG side effect.
	if let Some(assignment) = &assignment
		&& let WorkerOutcome::Completed(raw) = &outcome
	{
		let structured = parse_structured_worker_result(raw);
		if structured.status == WorkerResultStatus::Blocked {
			let branch = worktree.as_ref().map(|wt| wt.branch.clone());
			let worktree_path = worktree
				.as_ref()
				.map(|wt| wt.worktree_crate_root.display().to_string())
				.unwrap_or_else(|| "unrecorded worktree".to_string());
			let details = structured.artifact_summary();
			let escalation_note = match record_assignment_escalation(
				assignment,
				subagent_id,
				branch.clone(),
				format!("Worker #{subagent_id} reported blocked"),
				details,
				vec![format!(
					"Inspect `{worktree_path}` and resolve the escalation before Refinery."
				)],
			) {
				Ok(record) => format!("escalation #{} recorded", record.id),
				Err(reason) => format!("escalation not recorded ({reason})"),
			};
			return format!(
				"[git: worker #{subagent_id} reported blocked (status: blocked); {escalation_note}; `{branch_label}` and `{worktree_path}` preserved; no commit, WorkerReport, Refinery, or dispatch]",
				branch_label = branch.as_deref().unwrap_or("(no branch)"),
			);
		}
	}

	let Some(worktree) = worktree else {
		if let Some(assignment) = assignment {
			match outcome {
				WorkerOutcome::Completed(raw) => {
					let summary = artifact_summary_for_raw(&raw);
					if update_current_assignment_task(&assignment, subagent_id, |task| {
						task.status = ConvoyTaskStatus::Completed;
						task.record_evidence(EvidenceReceipt::new(
							EvidenceKind::WorkerReport,
							&assignment.convoy_id,
							&assignment.task_id,
							task.attempt,
							Some(subagent_id),
							None,
							None,
							&summary,
						));

						task.artifact_summary = Some(summary);
					})
					.is_err()
					{
						return format!(
							"[git: stale completion from worker #{subagent_id} ignored; task untouched]"
						);
					}
					if let Err(error) = automatic_dispatch(env, &assignment.convoy_id).await {
						return format!(
							"Convoy task completed, but next-wave dispatch failed: {error}"
						);
					}
				}
				WorkerOutcome::Failed(error) => {
					let _ = record_assignment_escalation(
						&assignment,
						subagent_id,
						None,
						format!("Subagent #{subagent_id} failed"),
						error,
						vec![
							"Inspect the subagent result and re-dispatch after steering."
								.to_string(),
						],
					);
				}
				WorkerOutcome::Cancelled => {}
			}
		}
		return String::new();
	};

	let branch = worktree.branch.clone();
	let worktree_path = worktree.worktree_crate_root.display().to_string();
	let summary = match outcome {
		WorkerOutcome::Completed(raw) => artifact_summary_for_raw(&raw),
		WorkerOutcome::Failed(error) => {
			if let Some(assignment) = assignment {
				let _ = record_assignment_escalation(
					&assignment,
					subagent_id,
					Some(branch.clone()),
					format!("Subagent #{subagent_id} failed"),
					error,
					vec![format!(
						"Inspect `{worktree_path}` and resume or replace the worker."
					)],
				);
			}
			return format!(
				"[git: worker failed; `{branch}` and `{worktree_path}` were preserved]"
			);
		}
		WorkerOutcome::Cancelled => return String::new(),
	};

	match commit_worktree_changes(
		&worktree,
		&format!("loop(task-{subagent_id}): isolated worker changes"),
	) {
		Ok(WorktreeCommitOutcome::NoChanges) => {
			if let Some(assignment) = assignment {
				if update_current_assignment_task(&assignment, subagent_id, |task| {
					task.status = ConvoyTaskStatus::Completed;
					task.record_evidence(EvidenceReceipt::new(
						EvidenceKind::WorkerReport,
						&assignment.convoy_id,
						&assignment.task_id,
						task.attempt,
						Some(subagent_id),
						Some(branch.clone()),
						None,
						&summary,
					));

					task.artifact_summary = Some(summary);
					task.branch = Some(branch.clone());
				})
				.is_err()
				{
					return format!(
						"[git: stale no-changes completion from worker #{subagent_id} ignored; task untouched]"
					);
				}
				let _ = remove_task_worktree(
					&WORKSPACE_ROOT,
					&worktree.worktree_git_root,
					Some(&branch),
					true,
				);
				if let Err(error) = automatic_dispatch(env, &assignment.convoy_id).await {
					return format!("[git: no changes; next-wave dispatch failed: {error}]");
				}
			}
			"[git: no changes; empty task worktree removed]".to_string()
		}
		Ok(WorktreeCommitOutcome::Committed {
			branch,
			commit_sha,
			changed_files,
			diff_stat,
		}) => {
			let scope_violations = if let Some(assignment) = &assignment {
				get_convoy(&assignment.convoy_id)
					.and_then(|convoy| {
						convoy
							.tasks
							.iter()
							.find(|task| task.id == assignment.task_id)
							.map(|task| {
								changed_files
									.iter()
									.filter(|path| !path_in_scope(path, &task.touch_paths))
									.cloned()
									.collect::<Vec<_>>()
							})
					})
					.unwrap_or_default()
			} else {
				Vec::new()
			};
			if !scope_violations.is_empty() {
				let details = format!("Out-of-scope files: {}", scope_violations.join(", "));
				if let Some(assignment) = assignment {
					if update_current_assignment_task(&assignment, subagent_id, |task| {
						task.status = ConvoyTaskStatus::Escalated;
						task.subagent_id = Some(subagent_id);
						task.branch = Some(branch.clone());
						task.commit_sha = Some(commit_sha.clone());
						task.worktree_git_root = Some(worktree.worktree_git_root.clone());
						task.record_evidence(EvidenceReceipt::new(
							EvidenceKind::WorkerReport,
							&assignment.convoy_id,
							&assignment.task_id,
							task.attempt,
							Some(subagent_id),
							Some(branch.clone()),
							Some(commit_sha.clone()),
							&details,
						));

						task.artifact_summary = Some(details.clone());
					})
					.is_err()
					{
						return format!(
							"[git: committed `{commit_sha}` on `{branch}`, but this worker is stale; scope escalation ignored]"
						);
					}
					let _ = record_assignment_escalation(
						&assignment,
						subagent_id,
						Some(branch.clone()),
						"Worker changed files outside `touch_paths`".to_string(),
						details,
						vec![
							"Split or revert the out-of-scope commit before Refinery."
								.to_string(),
						],
					);
				}
				return format!(
					"[git: committed `{commit_sha}` on `{branch}`, but out-of-scope files blocked Refinery]"
				);
			}

			let git_note = format!(
				"[git: committed `{}` on `{branch}`; {} file(s) changed]\n{}",
				commit_sha.chars().take(12).collect::<String>(),
				changed_files.len(),
				diff_stat
			);
			if let Some(assignment) = assignment {
				if update_current_assignment_task(&assignment, subagent_id, |task| {
					task.status = ConvoyTaskStatus::ReadyForRefinery;
					task.branch = Some(branch.clone());
					task.commit_sha = Some(commit_sha.clone());
					task.worktree_git_root = Some(worktree.worktree_git_root.clone());
					task.artifact_summary =
						Some(artifact_summary_with_diff(&summary, &diff_stat));
					task.record_evidence(EvidenceReceipt::new(
						EvidenceKind::WorkerReport,
						&assignment.convoy_id,
						&assignment.task_id,
						task.attempt,
						Some(subagent_id),
						Some(branch.clone()),
						Some(commit_sha.clone()),
						&git_note,
					));
				})
				.is_err()
				{
					return format!(
						"{git_note}\n[git: stale completion from worker #{subagent_id} ignored; no Refinery or dispatch]"
					);
				}
				let manual_landing = match current_assignment_task(&assignment, subagent_id) {
					Ok(task) => task.effective_contract().manual_landing,
					Err(reason) => {
						return format!(
							"{git_note}\n[git: completion became stale ({reason}); no Refinery or dispatch]"
						);
					}
				};
				if manual_landing {
					format!(
						"{git_note}\n[refinery: branch queued; awaiting manual landing approval; run `/refinery {}`]",
						assignment.convoy_id
					)
				} else if swarm_config_snapshot().auto_refinery {
					match automatic_refinery_after_completion(env, &assignment.convoy_id).await
					{
						Ok(Some(outcome)) => {
							format!("{git_note}\n[refinery: {}]", outcome.summary)
						}
						Ok(None) => format!(
							"{git_note}\n[refinery: branch queued; Convoy supervisor paused]"
						),
						Err(error) => format!("{git_note}\n[refinery error: {error}]"),
					}
				} else {
					format!("{git_note}\n[refinery: branch queued; run action `refinery`]")
				}
			} else {
				format!(
					"{git_note}\n[git: isolated branch retained; inspect with `git diff HEAD..{branch}` or merge after review]"
				)
			}
		}
		Err(error) => {
			if let Some(assignment) = assignment {
				let _ = record_assignment_escalation(
					&assignment,
					subagent_id,
					Some(branch.clone()),
					"Failed to commit worker worktree".to_string(),
					error.clone(),
					vec![format!("Inspect `{worktree_path}` and commit manually.")],
				);
			}
			format!("[git error: {error}; `{branch}` and `{worktree_path}` preserved]")
		}
	}
}
