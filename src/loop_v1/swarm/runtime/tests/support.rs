//! Shared test fixtures and helpers for swarm runtime tests.

use std::path::PathBuf;

use crate::loop_v1::dotenv::Env;
use crate::loop_v1::swarm::SwarmRole;
use crate::loop_v1::swarm::convoy::{
	Convoy, ConvoyAssignment, ConvoyTask, ConvoyTaskSpec, ConvoyTaskStatus, EscalationRecord,
	claim_ready_wave, create_convoy, get_convoy, list_escalations, update_convoy_task,
};
use crate::loop_v1::swarm::refinery::RefineryOutcome;

pub(super) fn rejected_task(retries: u32) -> ConvoyTask {
	ConvoyTask {
		id: "task-a".into(),
		title: "Task A".into(),
		prompt: "Implement the fix.".into(),
		role: SwarmRole::Polecat,
		depends_on: vec![],
		touch_paths: vec!["src/lib.rs".into()],
		acceptance_filter: None,
		model: None,
		max_turns: None,
		status: ConvoyTaskStatus::ReadyForRefinery,
		attempt: 5,
		subagent_id: Some(42),
		branch: Some("loop/task-42".into()),
		commit_sha: Some("deadbeefcafe".into()),
		worktree_git_root: Some(PathBuf::from("/tmp/loop-worktrees/task-42")),
		artifact_summary: Some("stale worker result".into()),
		refinery_retries: retries,
		contract: None,
		autonomy: None,
		tool_policy: None,
		evidence: Vec::new(),
	}
}

pub(super) fn test_env() -> Env {
	Env::from_toml_str("personal = \"sk-test\"\nor_url = \"https://example.test/v1\"")
		.expect("minimal env")
}

pub(super) fn claimed_convoy(task_id: &str) -> (Convoy, ConvoyAssignment) {
	let convoy = create_convoy(
		"Fence test",
		"Generation fencing",
		vec![ConvoyTaskSpec {
			id: task_id.into(),
			title: "Fenced task".into(),
			prompt: "do scoped work".into(),
			role: Some("polecat".into()),
			depends_on: vec![],
			touch_paths: vec!["src/loop_v1.rs".into()],
			acceptance_filter: None,
			model: None,
			max_turns: None,
			contract: None,
			autonomy: None,
			tool_policy: None,
		}],
	)
	.expect("valid convoy");
	let wave = claim_ready_wave(&convoy.id).expect("claim");
	assert_eq!(wave.len(), 1);
	assert_eq!(wave[0].1.status, ConvoyTaskStatus::Running);
	let attempt = wave[0].1.attempt;
	update_convoy_task(&convoy.id, task_id, |task| {
		task.subagent_id = Some(77);
	});
	let assignment = ConvoyAssignment {
		convoy_id: convoy.id.clone(),
		task_id: task_id.into(),
		attempt,
	};
	(convoy, assignment)
}

pub(super) fn task_of(convoy_id: &str) -> ConvoyTask {
	get_convoy(convoy_id)
		.expect("convoy still present")
		.tasks
		.remove(0)
}

pub(super) fn escalations_for(convoy_id: &str) -> Vec<EscalationRecord> {
	list_escalations(false)
		.into_iter()
		.filter(|record| record.convoy_id.as_deref() == Some(convoy_id))
		.collect()
}

pub(super) fn landed_outcome(
	branch: &str,
	commit: &str,
	summary: impl Into<String>,
) -> RefineryOutcome {
	RefineryOutcome {
		merged_branches: vec![branch.to_string()],
		merged_commit: Some(commit.to_string()),
		failed_branches: Vec::new(),
		fast_forwarded_host: true,
		summary: summary.into(),
	}
}
