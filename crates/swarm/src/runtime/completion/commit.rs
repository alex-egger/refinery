//! The worktree commit, and what it advances in the Convoy.
//!
//! Submodules:
//! - [`no_changes`]: the worker left nothing to commit.
//! - [`committed`]: the commit landed, in scope or not.
//! - [`failed`]: the worker failed, or the commit itself did.

use crate::{
	convoy::ConvoyAssignment,
	delegate::WorkerOutcome,
	worker_result::artifact_summary_for_raw,
	worktree::{TaskWorktree, WorktreeCommitOutcome, commit_worktree_changes},
};
use refinery_base::dotenv::Env;
use refinery_tools::workspace::workspace_root;

mod committed;
mod failed;
mod no_changes;

fn path_in_scope(changed_repo_path: &str, touch_paths: &[String]) -> bool {
	crate::worktree::path_in_scope(&workspace_root(), changed_repo_path, touch_paths)
}

/// Commit what the worker left in its worktree, then move the Convoy task as far as that
/// commit allows.
pub(super) async fn commit_and_advance(
	subagent_id: usize,
	assignment: Option<ConvoyAssignment>,
	worktree: TaskWorktree,
	outcome: WorkerOutcome,
	env: &Env,
) -> String {
	let branch = worktree.branch.clone();
	let worktree_path = worktree.worktree_crate_root.display().to_string();
	let summary = match outcome {
		WorkerOutcome::Completed(raw) => artifact_summary_for_raw(&raw),
		WorkerOutcome::Failed(error) => {
			return failed::worker_failed(
				subagent_id,
				assignment,
				&branch,
				&worktree_path,
				error,
			);
		}
		WorkerOutcome::Cancelled => return String::new(),
	};

	match commit_worktree_changes(
		&worktree,
		&format!("loop(task-{subagent_id}): isolated worker changes"),
	) {
		Ok(WorktreeCommitOutcome::NoChanges) => {
			no_changes::advance(subagent_id, assignment, worktree, branch, summary).await
		}
		Ok(WorktreeCommitOutcome::Committed {
			branch,
			commit_sha,
			changed_files,
			diff_stat,
		}) => {
			committed::advance(
				committed::Committed {
					subagent_id,
					assignment,
					worktree,
					branch,
					commit_sha,
					changed_files,
					diff_stat,
					summary,
				},
				env,
			)
			.await
		}
		Err(error) => failed::commit_failed(
			subagent_id,
			assignment,
			&branch,
			&worktree_path,
			error.to_string(),
		),
	}
}
