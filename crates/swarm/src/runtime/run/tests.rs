use super::*;

use serde_json::{Value, json};

/// One task, as the snapshot holds it. `manual_landing` adds the contract that asks for it.
fn task(id: &str, status: &str, manual_landing: Option<bool>) -> Value {
	let mut task = json!({
		"id": id,
		"title": id,
		"prompt": "do the thing",
		"role": "polecat",
		"depends_on": [],
		"touch_paths": ["src"],
		"acceptance_filter": null,
		"model": null,
		"max_turns": null,
		"status": status,
		"subagent_id": null,
		"branch": null,
		"commit_sha": null,
		"worktree_git_root": null,
		"artifact_summary": null,
		"refinery_retries": 0
	});
	if let Some(manual_landing) = manual_landing {
		task["contract"] = json!({
			"objective": "ship it",
			"acceptance": [],
			"manual_landing": manual_landing
		});
	}
	task
}

fn convoy(tasks: Vec<Value>) -> Convoy {
	serde_json::from_value(json!({
		"id": "convoy-1",
		"title": "a convoy",
		"goal": "ship it",
		"created_at_secs": 0,
		"tasks": tasks
	}))
	.expect("a convoy that parses")
}

#[test]
fn every_task_landed_is_completed() {
	let convoy = convoy(vec![
		task("a", "completed", None),
		task("b", "completed", None),
	]);
	assert_eq!(run_status(&convoy), "completed");
}

#[test]
fn a_failed_task_ends_the_run_as_failed() {
	let convoy = convoy(vec![
		task("a", "completed", None),
		task("b", "failed", None),
	]);
	assert_eq!(run_status(&convoy), "failed");
}

#[test]
fn an_escalated_task_ends_the_run_as_escalated() {
	let convoy = convoy(vec![task("a", "escalated", None)]);
	assert_eq!(run_status(&convoy), "escalated");
}

#[test]
fn a_branch_waiting_on_an_operator_is_not_completed() {
	let convoy = convoy(vec![task("a", "ready_for_refinery", Some(true))]);
	assert_eq!(run_status(&convoy), "awaiting_landing_approval");
}

#[test]
fn a_branch_the_automatic_refinery_will_not_take_is_reported_as_such() {
	let automatic = convoy(vec![task("a", "ready_for_refinery", Some(false))]);
	assert_eq!(run_status(&automatic), "awaiting_refinery");
	// A task with no contract of its own lands automatically, so it waits on the Refinery too.
	let legacy = convoy(vec![task("a", "ready_for_refinery", None)]);
	assert_eq!(run_status(&legacy), "awaiting_refinery");
}

#[test]
fn a_task_that_never_ran_is_blocked() {
	let convoy = convoy(vec![
		task("a", "completed", None),
		task("b", "pending", None),
	]);
	assert_eq!(run_status(&convoy), "blocked");
}

#[test]
fn what_went_wrong_outranks_what_is_waiting_however_the_tasks_are_ordered() {
	let failed = convoy(vec![
		task("a", "ready_for_refinery", Some(true)),
		task("b", "failed", None),
	]);
	assert_eq!(run_status(&failed), "failed");
	// A pending task ahead of the escalation must not hide it: a blocked task is a
	// consequence of the escalation, not a different ending.
	let escalated = convoy(vec![
		task("a", "pending", None),
		task("b", "escalated", None),
	]);
	assert_eq!(run_status(&escalated), "escalated");
	let operator = convoy(vec![
		task("a", "pending", None),
		task("b", "ready_for_refinery", Some(true)),
	]);
	assert_eq!(run_status(&operator), "awaiting_landing_approval");
}

#[test]
fn a_task_is_reported_with_its_role_and_its_status() {
	let convoy = convoy(vec![task("impl", "completed", None)]);
	let report = RunTaskReport::from_task(&convoy.tasks[0]);
	assert_eq!(report.id, "impl");
	assert_eq!(report.role, "polecat");
	assert_eq!(report.status, "completed");
}
