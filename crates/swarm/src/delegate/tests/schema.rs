use super::*;

#[test]
fn delegate_schema_exposes_canonical_roles() {
	let schema = DelegateTask.parameters();
	let roles = schema["properties"]["role"]["enum"]
		.as_array()
		.expect("role enum");
	for role in refinery_base::role_launch::CANONICAL_ROLE_NAMES {
		assert!(roles.contains(&json!(role)), "schema missing {role}");
	}
}

#[test]
fn delegate_schema_exposes_scope_and_report_fields_for_single_and_batch() {
	let schema = <DelegateTask as rig::tool::Tool>::parameters(&DelegateTask);
	let props = &schema["properties"];
	assert_eq!(props["owns"]["type"], "array");
	assert_eq!(props["owns"]["items"]["type"], "string");
	assert_eq!(props["reads"]["type"], "array");
	assert_eq!(props["reads"]["items"]["type"], "string");
	assert_eq!(props["json_output"]["type"], "boolean");
	assert_eq!(props["summary_only"]["type"], "boolean");

	let batch_props = &props["tasks"]["items"]["properties"];
	assert_eq!(batch_props["owns"]["type"], "array");
	assert_eq!(batch_props["owns"]["items"]["type"], "string");
	assert_eq!(batch_props["reads"]["type"], "array");
	assert_eq!(batch_props["reads"]["items"]["type"], "string");

	let parsed: DelegateTaskArgs = serde_json::from_str(
		r#"{
			"task": "edit module",
			"owns": ["src/a.rs"],
			"reads": ["src/b.rs"],
			"json_output": true,
			"summary_only": true,
			"tasks": [
				{"prompt": "sub 1", "owns": ["src/x.rs"], "reads": ["src/y.rs"]}
			]
		}"#,
	)
	.expect("deserialize args");
	assert_eq!(parsed.owns, Some(vec!["src/a.rs".to_string()]));
	assert_eq!(parsed.reads, Some(vec!["src/b.rs".to_string()]));
	assert_eq!(parsed.json_output, Some(true));
	assert_eq!(parsed.summary_only, Some(true));
	let first = &parsed.tasks.unwrap()[0];
	assert_eq!(first.owns, Some(vec!["src/x.rs".to_string()]));
	assert_eq!(first.reads, Some(vec!["src/y.rs".to_string()]));

	// Legacy SubagentRecord JSON without new fields deserializes cleanly via serde defaults.
	let legacy_record: SubagentRecord = serde_json::from_str(
		r#"{
			"id": 99,
			"role": "polecat",
			"model": "cheap",
			"prompt": "legacy prompt",
			"status": "completed",
			"elapsed_ms": 500
		}"#,
	)
	.expect("legacy record deserializes");
	assert_eq!(legacy_record.cached_tokens, 0);
	assert_eq!(legacy_record.retries, 0);
	assert!(legacy_record.owns.is_empty());
	assert!(legacy_record.reads.is_empty());
	assert!(legacy_record.base_revision.is_none());
	assert!(legacy_record.head_revision.is_none());
	assert!(legacy_record.changed_files.is_empty());
	assert!(legacy_record.off_scope_files.is_empty());
	assert!(legacy_record.diff_stat.is_none());
}

#[test]
fn telemetry_manifest_distinguishes_missing_cost_and_budget_stop() {
	let mut record = make_record(77_000, "completed");
	let meta = super::super::report::record_meta(&record).join(" · ");
	assert!(meta.contains("spend: unavailable"));
	assert!(meta.contains("prompt: ?"));
	let manifest = super::super::report::SubagentManifest::from_record(&record);
	let value = serde_json::to_value(manifest).expect("manifest JSON");
	assert_eq!(value["cost_reported"], false);
	assert_eq!(value["stop_reason"], "completed");
	assert!(value.get("prompt_tokens").is_none());
	record.cost_usd = 0.01;
	assert!(
		super::super::report::record_meta(&record)
			.join(" · ")
			.contains("spend: $0.01000")
	);
	assert!(super::super::report::SubagentManifest::from_record(&record).cost_reported);
	record.cost_usd = 0.0;

	record.budget_exhausted = Some("token budget reached".to_string());
	let manifest = super::super::report::SubagentManifest::from_record(&record);
	let value = serde_json::to_value(manifest).expect("manifest JSON");
	assert_eq!(value["stop_reason"], "budget_exhausted");
}

#[tokio::test]
async fn cached_tokens_retries_and_json_summary_manifest_rendering() {
	let guard = COUNTER_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
	let task_id = 77_001;
	let long_raw_output = format!(
		"Implemented telemetry foundation cleanly.\n{}",
		"Detailed line of raw worker output.\n".repeat(40)
	);
	if let Ok(mut records) = SUBAGENT_RECORDS.write() {
		let mut rec = make_record(task_id, "running");
		rec.owns = vec!["src/tools/delegate".into()];
		rec.reads = vec!["src/tools/delegate".into(), "src/swarm".into()];
		records.push(rec);
	}

	super::super::state::record_turn_telemetry(
		task_id,
		1,
		20,
		&TurnUsageSummary {
			input_tokens: Some(1_000),
			output_tokens: Some(500),
			total_tokens: Some(1_500),
			cached_tokens: Some(900),
			turn_cost: Some(0.002),
			..TurnUsageSummary::default()
		},
		120,
	);
	super::super::state::record_subagent_retry(task_id);
	super::super::state::record_subagent_retry(task_id);
	super::super::state::record_turn_telemetry(
		task_id,
		2,
		20,
		&TurnUsageSummary {
			input_tokens: Some(1_200),
			output_tokens: Some(900),
			total_tokens: Some(2_100),
			cached_tokens: Some(1_600),
			turn_cost: Some(0.003),
			..TurnUsageSummary::default()
		},
		340,
	);
	super::super::state::update_subagent_revision_metadata(
		task_id,
		Some("111111111111".into()),
		Some("222222222222".into()),
		vec![
			"src/tools/delegate/spec.rs".into(),
			"src/unrelated.rs".into(),
		],
		vec!["src/unrelated.rs".into()],
		Some(" 2 files changed, 40 insertions(+)".into()),
	);
	ACTIVE_SUBAGENTS.fetch_add(1, Ordering::Relaxed);
	finish_subagent(
		task_id,
		WorkerOutcome::Completed(long_raw_output.clone()),
		450,
		false,
	);
	drop(guard);

	let rec = get_subagent_record(task_id).expect("record exists");
	assert_eq!(rec.tokens_used, 3_600);
	assert_eq!(rec.cached_tokens, 2_500);
	assert_eq!(rec.prompt_tokens, Some(2_200));
	assert_eq!(rec.completion_tokens, Some(1_400));
	assert!(rec.cost_reported);
	assert_eq!(rec.retries, 2);
	assert_eq!(rec.turns_used, 2);
	assert_eq!(rec.base_revision.as_deref(), Some("111111111111"));
	assert_eq!(rec.head_revision.as_deref(), Some("222222222222"));
	assert_eq!(rec.off_scope_files, vec!["src/unrelated.rs".to_string()]);

	// 1. Default human result action still returns full raw output verbatim.
	let raw = super::super::tool::delegate_task_exec(
		serde_json::from_value(serde_json::json!({
			"action": "result",
			"task_id": task_id
		}))
		.unwrap(),
	)
	.await
	.expect("default result");
	assert!(raw.starts_with(&format!("--- Result for Subagent #{task_id} (")));
	assert!(raw.contains(&long_raw_output));
	assert!(raw.contains("prompt: 2200"));
	assert!(raw.contains("completion: 1400"));
	assert!(raw.contains("spend: $0.00500"));

	// 2. summary_only human report is concise and omits the full raw body.
	let human_summary = super::super::tool::delegate_task_exec(
		serde_json::from_value(serde_json::json!({
			"action": "result",
			"task_id": task_id,
			"summary_only": true
		}))
		.unwrap(),
	)
	.await
	.expect("summary result");
	assert!(human_summary.contains("cached: 2500"));
	assert!(human_summary.contains("retries: 2"));
	assert!(human_summary.contains("off_scope_files: src/unrelated.rs"));
	assert!(human_summary.len() < long_raw_output.len());

	// 3. json_output result action renders structured concise JSON manifest.
	let json_manifest = super::super::tool::delegate_task_exec(
		serde_json::from_value(serde_json::json!({
			"action": "result",
			"task_id": task_id,
			"json_output": true
		}))
		.unwrap(),
	)
	.await
	.expect("json result");
	let v: serde_json::Value = serde_json::from_str(&json_manifest).expect("valid json");
	assert_eq!(v["id"], task_id);
	assert_eq!(v["tokens_used"], 3600);
	assert_eq!(v["prompt_tokens"], 2200);
	assert_eq!(v["completion_tokens"], 1400);
	assert_eq!(v["cost_reported"], true);
	assert_eq!(v["stop_reason"], "completed");
	assert_eq!(v["cached_tokens"], 2500);
	assert_eq!(v["retries"], 2);
	assert_eq!(v["base_revision"], "111111111111");
	assert_eq!(v["head_revision"], "222222222222");
	assert_eq!(
		v["changed_files"],
		serde_json::json!(["src/tools/delegate/spec.rs", "src/unrelated.rs"])
	);
	assert_eq!(
		v["off_scope_files"],
		serde_json::json!(["src/unrelated.rs"])
	);
	assert_eq!(v["raw_output_available"], true);
	assert_eq!(v["output_chars"], long_raw_output.chars().count());
	let summary_text = v["summary"].as_str().expect("summary");
	assert!(
		summary_text.chars().count() <= 240,
		"{} chars",
		summary_text.chars().count()
	);

	// 4. list action with json_output renders structured pool + tasks JSON.
	let list_json = super::super::tool::delegate_task_exec(
		serde_json::from_value(serde_json::json!({
			"action": "list",
			"status_filter": "completed",
			"json_output": true
		}))
		.unwrap(),
	)
	.await
	.expect("json list");
	let lv: serde_json::Value = serde_json::from_str(&list_json).expect("valid list json");
	assert!(lv["pool"]["total"].as_u64().unwrap() >= 1);
	assert!(
		lv["tasks"]
			.as_array()
			.unwrap()
			.iter()
			.any(|t| t["id"] == task_id && t["cached_tokens"] == 2500)
	);
	drop_record(task_id);
}

#[tokio::test]
async fn unicode_revisions_and_json_summary_are_char_safe_and_bounded() {
	let guard = COUNTER_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
	let task_id = 79_002;
	if let Ok(mut records) = SUBAGENT_RECORDS.write() {
		records.push(make_record(task_id, "running"));
	}
	ACTIVE_SUBAGENTS.fetch_add(1, Ordering::Relaxed);
	let base = format!("{}deadbeef", "🦀".repeat(9));
	let head = format!("{}cafebabe", "λ".repeat(20));
	super::super::state::update_subagent_revision_metadata(
		task_id,
		Some(base.clone()),
		Some(head.clone()),
		vec![],
		vec![],
		None,
	);
	let raw = format!("First line.\n{}\ntrailing", "🦀".repeat(300));
	finish_subagent(task_id, WorkerOutcome::Completed(raw), 1, false);
	drop(guard);

	let summary_only = super::super::tool::delegate_task_exec(
		serde_json::from_value(serde_json::json!({
			"action": "result",
			"task_id": task_id,
			"summary_only": true
		}))
		.expect("valid args"),
	)
	.await
	.expect("summary result");
	let expected_base: String = base.chars().take(12).collect();
	let expected_head: String = head.chars().take(12).collect();
	assert!(
		summary_only.contains(&format!("revisions: {expected_base} -> {expected_head}")),
		"{summary_only}"
	);
	assert!(!summary_only.contains('\u{fffd}'));

	let record = get_subagent_record(task_id).expect("record exists");
	let manifest = super::super::report::SubagentManifest::from_record(&record);
	let summary = manifest.summary.expect("bounded json summary");
	assert!(summary.chars().count() <= 240);
	assert!(summary.ends_with('…'), "{summary}");
	drop_record(task_id);
}
