//! The commit landed. Either the worker touched files outside its task's `touch_paths`, which
//! escalates and blocks Refinery, or the task moves on to Refinery and whatever follows it.

use crate::{
	convoy::{
		ConvoyAssignment, ConvoyTaskStatus, current_assignment_task, get_convoy,
		record_assignment_escalation, update_current_assignment_task,
	},
	worker_result::artifact_summary_with_diff,
	worktree::TaskWorktree,
};
use refinery_base::dotenv::Env;
use refinery_base::swarm_config_snapshot;

use super::super::super::scheduler::automatic_refinery_after_completion;
use super::super::worker_report_receipt;
use super::path_in_scope;

/// What one committed worktree left behind, and the Convoy task it belongs to.
pub(super) struct Committed {
	pub(super) subagent_id: usize,
	pub(super) assignment: Option<ConvoyAssignment>,
	pub(super) worktree: TaskWorktree,
	pub(super) branch: String,
	pub(super) commit_sha: String,
	pub(super) changed_files: Vec<String>,
	pub(super) diff_stat: String,
	pub(super) summary: String,
}

/// Move the task as far as the commit allows: escalate an out-of-scope commit, or hand an
/// in-scope one to Refinery.
pub(super) async fn advance(c: Committed, env: &Env) -> String {
	let Committed {
		subagent_id,
		assignment,
		worktree,
		branch,
		commit_sha,
		changed_files,
		diff_stat,
		summary,
	} = c;

	let violations = scope_violations(assignment.as_ref(), &changed_files);
	if !violations.is_empty() {
		return escalate(
			subagent_id,
			assignment,
			worktree,
			branch,
			commit_sha,
			violations,
		);
	}

	let git_note = format!(
		"[git: committed `{}` on `{branch}`; {} file(s) changed]\n{}",
		commit_sha.chars().take(12).collect::<String>(),
		changed_files.len(),
		diff_stat
	);
	let Some(assignment) = assignment else {
		return format!(
			"{git_note}\n[git: isolated branch retained; inspect with `git diff HEAD..{branch}` or merge after review]"
		);
	};
	if update_current_assignment_task(&assignment, subagent_id, |task| {
		task.status = ConvoyTaskStatus::ReadyForRefinery;
		task.branch = Some(branch.clone());
		task.commit_sha = Some(commit_sha.clone());
		task.worktree_git_root = Some(worktree.worktree_git_root.clone());
		task.artifact_summary = Some(artifact_summary_with_diff(&summary, &diff_stat));
		task.record_evidence(worker_report_receipt(
			&assignment,
			task.attempt,
			subagent_id,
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
		match automatic_refinery_after_completion(env, &assignment.convoy_id).await {
			Ok(Some(outcome)) => format!("{git_note}\n[refinery: {}]", outcome.summary),
			Ok(None) => {
				format!("{git_note}\n[refinery: branch queued; Convoy supervisor paused]")
			}
			Err(error) => format!("{git_note}\n[refinery error: {error}]"),
		}
	} else {
		format!("{git_note}\n[refinery: branch queued; run action `refinery`]")
	}
}

/// The changed files this task's `touch_paths` do not cover, or nothing when there is no
/// assignment to check them against.
fn scope_violations(
	assignment: Option<&ConvoyAssignment>,
	changed_files: &[String],
) -> Vec<String> {
	let Some(assignment) = assignment else {
		return Vec::new();
	};
	get_convoy(&assignment.convoy_id)
		.and_then(|convoy| {
			convoy
				.tasks
				.iter()
				.find(|task| task.id == assignment.task_id)
				.map(|task| {
					changed_files
						.iter()
						.filter(|path| {
							refinery_tools::workspace::is_protected_rel(path)
								|| !path_in_scope(path, &task.touch_paths)
						})
						.cloned()
						.collect::<Vec<_>>()
				})
		})
		.unwrap_or_default()
}

/// Escalate a commit that touched files outside the task's scope, and say Refinery is blocked.
/// With no assignment there is no task to escalate on, and only the report says so.
fn escalate(
	subagent_id: usize,
	assignment: Option<ConvoyAssignment>,
	worktree: TaskWorktree,
	branch: String,
	commit_sha: String,
	scope_violations: Vec<String>,
) -> String {
	let details = format!(
		"Out-of-scope or protected files: {}",
		scope_violations.join(", ")
	);
	if let Some(assignment) = assignment {
		if update_current_assignment_task(&assignment, subagent_id, |task| {
			task.status = ConvoyTaskStatus::Escalated;
			task.subagent_id = Some(subagent_id);
			task.branch = Some(branch.clone());
			task.commit_sha = Some(commit_sha.clone());
			task.worktree_git_root = Some(worktree.worktree_git_root.clone());
			task.record_evidence(worker_report_receipt(
				&assignment,
				task.attempt,
				subagent_id,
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
			"Worker changed files outside `touch_paths`, or touched the harness's verification apparatus"
				.to_string(),
			details,
			vec!["Split or revert the out-of-scope commit before Refinery.".to_string()],
		);
	}
	format!(
		"[git: committed `{commit_sha}` on `{branch}`, but out-of-scope files blocked Refinery]"
	)
}

#[cfg(test)]
mod tests;
