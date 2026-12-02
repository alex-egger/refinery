use super::state::{SUBAGENT_RECORDS, get_subagent_record};
use rig::tool::ToolExecutionError;

pub(super) async fn land_delegate_task(
	task_id: Option<usize>,
) -> Result<String, ToolExecutionError> {
	let task_id = task_id.ok_or_else(|| ToolExecutionError::other("land requires task_id"))?;
	if crate::loop_v1::swarm::swarm_config_snapshot().mode
		!= crate::loop_v1::swarm::OrchestratorMode::Standard
	{
		return Err(ToolExecutionError::other(
			"standalone delegate landing is available only in standard root mode",
		));
	}
	let record = get_subagent_record(task_id)
		.ok_or_else(|| ToolExecutionError::other(format!("no task #{task_id}")))?;
	if let Some(revision) = record.landed_revision.clone() {
		return Ok(format!(
			"{{\"task_id\":{task_id},\"delivery_state\":\"landed\",\"landed_revision\":\"{revision}\"}}"
		));
	}
	if record.status == "running" || record.status == "queued" {
		return Err(ToolExecutionError::other(
			"cannot land a running or queued worker",
		));
	}
	let commit = record
		.head_revision
		.clone()
		.ok_or_else(|| ToolExecutionError::other("worker has no committed head revision"))?;
	let worktree = record
		.worktree
		.clone()
		.ok_or_else(|| ToolExecutionError::other("worker has no isolated worktree"))?;
	let branch = record
		.branch
		.clone()
		.filter(|branch| !branch.trim().is_empty())
		.unwrap_or_else(|| format!("loop/task-{task_id}"));
	let candidate = crate::loop_v1::swarm::refinery::RefineryCandidate {
		label: format!("task-{task_id}@{commit}"),
		branch,
		worktree_git_root: Some(std::path::PathBuf::from(worktree)),
		acceptance_filter: None,
	};
	let host = crate::loop_v1::tools::workspace::workspace_root();
	let outcome =
		crate::loop_v1::swarm::refinery::run_refinery_batch(&host, &[candidate], false)
			.await
			.map_err(|error| {
				ToolExecutionError::other(format!("refinery landing refused: {error}"))
			})?;
	let landed = validate_landing_outcome(&outcome).map_err(ToolExecutionError::other)?;
	let mut records = SUBAGENT_RECORDS.write().unwrap_or_else(|e| e.into_inner());
	let record = records
		.iter_mut()
		.find(|record| record.id == task_id)
		.ok_or_else(|| ToolExecutionError::other("task disappeared during landing"))?;
	record.landed_revision = Some(landed.clone());
	record.status = "completed".into();
	record.error = None;
	record.result = Some(format!("Landed through Refinery at {landed}"));
	Ok(format!(
		"{{\"task_id\":{task_id},\"delivery_state\":\"landed\",\"landed_revision\":\"{landed}\"}}"
	))
}

fn validate_landing_outcome(
	outcome: &crate::loop_v1::swarm::refinery::RefineryOutcome,
) -> Result<String, String> {
	if !outcome.fast_forwarded_host {
		return Err(format!(
			"refinery did not fast-forward the host; refusing to mark landed: {}",
			outcome.summary
		));
	}
	if outcome.merged_branches.is_empty() {
		return Err(
			"refinery fast-forwarded no candidate branches; refusing to mark landed".into(),
		);
	}
	if !outcome.failed_branches.is_empty() {
		return Err(format!(
			"refinery verification failed: {}",
			outcome
				.failed_branches
				.iter()
				.map(|(branch, error)| format!("{branch}: {error}"))
				.collect::<Vec<_>>()
				.join("; ")
		));
	}
	outcome
		.merged_commit
		.clone()
		.ok_or_else(|| "refinery reported no merged commit".into())
}

#[cfg(test)]
mod tests {
	use super::validate_landing_outcome;
	use crate::loop_v1::swarm::refinery::RefineryOutcome;

	fn outcome(fast_forwarded_host: bool) -> RefineryOutcome {
		RefineryOutcome {
			merged_branches: vec!["loop/task-1".into()],
			merged_commit: Some("abc123".into()),
			failed_branches: Vec::new(),
			fast_forwarded_host,
			summary: "test outcome".into(),
		}
	}

	#[test]
	fn landing_requires_a_real_host_fast_forward() {
		let error = validate_landing_outcome(&outcome(false)).expect_err("must refuse");
		assert!(error.contains("did not fast-forward"));
	}

	#[test]
	fn landing_accepts_a_verified_fast_forward() {
		assert_eq!(validate_landing_outcome(&outcome(true)).unwrap(), "abc123");
	}
}
