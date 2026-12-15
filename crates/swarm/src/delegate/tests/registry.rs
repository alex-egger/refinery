use super::*;

#[test]
fn subagent_tracker_records_active_and_history() {
	let _guard = COUNTER_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());

	let initial_active = active_subagent_count();
	let initial_len = list_subagent_records().len();

	// Record a simulated subagent execution
	ACTIVE_SUBAGENTS.fetch_add(1, Ordering::SeqCst);
	assert_eq!(active_subagent_count(), initial_active + 1);

	let task_id = NEXT_TASK_ID.fetch_add(1, Ordering::Relaxed);
	if let Ok(mut records) = SUBAGENT_RECORDS.write() {
		records.push(SubagentRecord {
			id: task_id,
			role: "research".to_string(),
			model: "cheap".to_string(),
			prompt: "find usages of AstQuery".to_string(),
			status: "active".to_string(),
			max_turns: DEFAULT_SUBAGENT_MAX_TURNS,
			..Default::default()
		});
	}

	ACTIVE_SUBAGENTS.fetch_sub(1, Ordering::SeqCst);
	assert_eq!(active_subagent_count(), initial_active);

	if let Ok(mut records) = SUBAGENT_RECORDS.write()
		&& let Some(r) = records.iter_mut().rev().find(|r| r.id == task_id)
	{
		r.status = "completed".to_string();
		r.elapsed_ms = 420;
		r.result = Some("found 3 usages".to_string());
	}

	let records = list_subagent_records();
	assert_eq!(records.len(), initial_len + 1);
	let last = records.last().unwrap();
	assert_eq!(last.status, "completed");
	assert_eq!(last.role, "research");
	assert_eq!(last.elapsed_ms, 420);
	assert_eq!(last.result.as_deref(), Some("found 3 usages"));

	let rec = get_subagent_record(task_id);
	assert!(rec.is_some());
	assert_eq!(rec.unwrap().id, task_id);
}

#[test]
fn terminal_background_ids_select_only_finished_background_records() {
	let _guard = COUNTER_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
	let ids = [
		(2_910_001, "completed", true),
		(2_910_002, "failed", true),
		(2_910_003, "cancelled", true),
		(2_910_004, "running", true),
		(2_910_005, "queued", true),
		(2_910_006, "completed", false),
	];
	if let Ok(mut records) = SUBAGENT_RECORDS.write() {
		for (id, status, background) in ids {
			let mut record = make_record(id, status);
			record.background = background;
			records.push(record);
		}
	}

	let synced = SubagentRecord::terminal_background_ids();
	assert_eq!(
		synced,
		vec![2_910_001, 2_910_002, 2_910_003],
		"only terminal background workers should be resynced"
	);

	for (id, _, _) in ids {
		drop_record(id);
	}
}

#[test]
fn session_scoped_registry_helpers_exclude_legacy_and_other_sessions() {
	let _guard = COUNTER_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
	let records = [
		(2_920_001, "completed", true, Some(11)),
		(2_920_002, "failed", true, Some(11)),
		(2_920_003, "running", false, Some(11)),
		(2_920_004, "queued", false, Some(11)),
		(2_920_005, "completed", false, Some(11)),
		(2_920_006, "completed", true, Some(12)),
		(2_920_007, "completed", true, None),
	];
	if let Ok(mut registry) = SUBAGENT_RECORDS.write() {
		for (id, status, background, session) in records {
			let mut record = make_record(id, status);
			record.background = background;
			record.interactive_session = session;
			registry.push(record);
		}
	}

	assert_eq!(interactive_session_for_task(2_920_001), Some(11));
	assert_eq!(interactive_session_for_task(2_920_007), None);
	assert_eq!(interactive_session_for_task(usize::MAX), None);
	assert_eq!(
		terminal_background_ids_for_session(11),
		vec![2_920_001, 2_920_002],
		"only this session's terminal background workers qualify"
	);
	assert_eq!(
		SubagentRecord::terminal_background_ids_for_session(11),
		vec![2_920_001, 2_920_002]
	);
	assert_eq!(terminal_background_ids_for_session(12), vec![2_920_006]);
	assert_eq!(session_subagent_counts(11), (1, 1, 2));
	assert_eq!(session_subagent_counts(12), (0, 0, 1));
	assert!(SubagentRecord::terminal_background_ids().contains(&2_920_007));

	for (id, _, _, _) in records {
		drop_record(id);
	}
}

#[tokio::test]
#[allow(
	clippy::await_holding_lock,
	reason = "serializes test access to shared globals across in-memory futures"
)]
async fn prepared_subagent_captures_interactive_session_at_registration() {
	let _guard = COUNTER_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
	let (task_id, recorded) = with_interactive_session(31, async {
		let prepared = prepare_subagent_launch(
			SubagentSpec {
				prompt: "session scoped scout".to_string(),
				role: Some("research".to_string()),
				..Default::default()
			},
			false,
		)
		.expect("prepared scoped scout");
		let record = get_subagent_record(prepared.task_id).expect("queued record");
		(prepared.task_id, record.interactive_session)
	})
	.await;

	assert_eq!(recorded, Some(31));
	assert_eq!(interactive_session_for_task(task_id), Some(31));
	assert_eq!(current_interactive_session(), None);
	QUEUED_SUBAGENTS.fetch_sub(1, Ordering::SeqCst);
	finish_subagent(task_id, WorkerOutcome::Cancelled, 0, false);
}

#[tokio::test]
async fn finished_record_keeps_raw_output_and_exposes_bounded_structured_capture() {
	let guard = COUNTER_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
	let task_id = 79_001;
	if let Ok(mut records) = SUBAGENT_RECORDS.write() {
		records.push(make_record(task_id, "running"));
	}
	ACTIVE_SUBAGENTS.fetch_add(1, Ordering::Relaxed);
	let raw = "Implemented the structured capture boundary.\n\n[[WORKER_RESULT]]\n```json\n{\"status\":\"blocked\",\"summary\":\"needs review\",\"findings\":[\"scope check pending\"],\"changed_files\":[\"src/swarm.rs\"],\"verification\":\"cargo check ok\",\"future_field\":true}\n```\n".to_string();
	finish_subagent(task_id, WorkerOutcome::Completed(raw.clone()), 19, false);
	drop(guard);

	let record = get_subagent_record(task_id).expect("finished record exists");
	assert_eq!(record.status, "completed");
	assert_eq!(record.result.as_deref(), Some(raw.as_str()));
	let structured = record.structured().expect("structured capture");
	assert_eq!(structured.status.as_str(), "blocked");
	assert_eq!(structured.summary, "needs review");
	assert_eq!(structured.findings, vec!["scope check pending".to_string()]);
	assert_eq!(structured.changed_files, vec!["src/swarm.rs".to_string()]);
	assert_eq!(structured.verification, "cargo check ok");
	assert_eq!(record.clone().structured(), Some(structured.clone()));
	let restored: SubagentRecord =
		serde_json::from_str(&serde_json::to_string(&record).unwrap()).unwrap();
	assert_eq!(restored.structured, Some(structured));

	let manifest = super::super::tool::delegate_task_exec(
		serde_json::from_value(json!({
			"action": "result",
			"task_id": task_id,
			"json_output": true
		}))
		.expect("valid args"),
	)
	.await
	.expect("json result");
	let value: serde_json::Value =
		serde_json::from_str(&manifest).expect("valid json manifest");
	assert_eq!(value["structured"]["status"], "blocked");
	assert_eq!(value["structured"]["summary"], "needs review");
	assert_eq!(value["structured"]["verification"], "cargo check ok");
	assert_eq!(value["summary"], "needs review");
	assert_eq!(value["output_chars"], raw.chars().count());
	assert_eq!(value["raw_output_available"], true);

	let summary_only = super::super::tool::delegate_task_exec(
		serde_json::from_value(json!({
			"action": "result",
			"task_id": task_id,
			"summary_only": true
		}))
		.expect("valid args"),
	)
	.await
	.expect("summary result");
	assert!(summary_only.contains("result: blocked"));
	assert!(summary_only.contains("needs review"));
	assert!(summary_only.contains("raw output"));
	drop_record(task_id);
}

#[tokio::test]
#[allow(
	clippy::await_holding_lock,
	reason = "serializes test access to shared globals across in-memory futures"
)]
async fn prepared_subagent_retains_complete_originating_session() {
	let _guard = COUNTER_TEST_LOCK.lock().unwrap();
	let budget = Arc::new(SharedBudget::default());
	let scope = SessionScope::interactive(77, Arc::clone(&budget));
	let prepared = with_session_scope(scope, async {
		prepare_subagent_launch(
			SubagentSpec {
				prompt: "read only".to_string(),
				role: Some("research".to_string()),
				..Default::default()
			},
			false,
		)
	})
	.await
	.expect("prepared launch should retain its session");
	assert_eq!(prepared.session_scope.interactive_id, Some(77));
	assert!(Arc::ptr_eq(&prepared.session_scope.budget, &budget));
	let session_workspace = prepared.session_scope.workspace.as_ref().unwrap();
	assert_eq!(session_workspace.root, WORKSPACE_ROOT.as_path());
	assert!(prepared.task_worktree.is_none());
	assert!(prepared.scope.read_only);
	QUEUED_SUBAGENTS.fetch_sub(1, Ordering::Relaxed);
	finish_subagent(
		prepared.task_id,
		WorkerOutcome::Completed("test cleanup".into()),
		0,
		false,
	);
}

#[tokio::test]
#[allow(
	clippy::await_holding_lock,
	reason = "serializes test access to shared globals across in-memory futures"
)]
async fn an_empty_branch_is_said_by_the_status_and_result_reads_and_a_committed_one_is_not() {
	let _guard = COUNTER_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
	let base = "528c41a12b34";
	let empty_id = 94_001;
	let worked_id = 94_002;
	if let Ok(mut records) = SUBAGENT_RECORDS.write() {
		let mut empty = make_record(empty_id, "completed");
		empty.branch = Some("loop/task-9401".to_string());
		empty.base_revision = Some(base.to_string());
		empty.head_revision = Some(base.to_string());
		empty.result = Some("researched the call sites; nothing needed changing".to_string());
		records.push(empty);
		records.push(make_record(worked_id, "completed"));
	}
	super::super::state::mark_empty_branch(empty_id, base);

	let sentence = format!("finished with an empty branch: no commit over {base}");

	// The result read, in full and in summary, names the empty branch.
	for summary_only in [false, true] {
		let mut args = json!({ "action": "result", "task_id": empty_id });
		if summary_only {
			args["summary_only"] = json!(true);
		}
		let shown = super::super::tool::delegate_task_exec(
			serde_json::from_value(args).expect("valid args"),
		)
		.await
		.expect("result read");
		assert!(
			shown.contains(&sentence),
			"summary_only={summary_only}: {shown}"
		);
	}

	// The status read names it, in the table and in the manifest.
	let shown = super::super::tool::delegate_task_exec(
		serde_json::from_value(json!({
			"action": "status",
			"status_filter": "completed",
			"limit": 20
		}))
		.expect("valid args"),
	)
	.await
	.expect("status read");
	assert!(
		shown.contains(&format!("#{empty_id} {sentence}")),
		"{shown}"
	);
	let manifest = super::super::tool::delegate_task_exec(
		serde_json::from_value(json!({
			"action": "status",
			"status_filter": "completed",
			"limit": 20,
			"json_output": true
		}))
		.expect("valid args"),
	)
	.await
	.expect("status manifest");
	let value: serde_json::Value = serde_json::from_str(&manifest).expect("valid json");
	let tasks = value["tasks"].as_array().expect("tasks listed");
	let empty = tasks
		.iter()
		.find(|task| task["id"].as_u64() == Some(empty_id as u64))
		.expect("the empty worker is listed");
	assert_eq!(empty["empty_branch"].as_str(), Some(base));
	let worked = tasks
		.iter()
		.find(|task| task["id"].as_u64() == Some(worked_id as u64))
		.expect("the committed worker is listed");
	assert!(worked.get("empty_branch").is_none());

	// A worker whose branch holds a commit over its base says nothing of the kind.
	let shown = super::super::tool::delegate_task_exec(
		serde_json::from_value(json!({
			"action": "result",
			"task_id": worked_id,
			"summary_only": true
		}))
		.expect("valid args"),
	)
	.await
	.expect("committed result read");
	assert!(!shown.contains("empty branch"), "{shown}");

	drop_record(empty_id);
	drop_record(worked_id);
}
