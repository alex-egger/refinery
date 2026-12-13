use serde_json::json;

use super::*;

fn request() -> AgentRequest {
	AgentRequest {
		schema_version: 1,
		prompt: "fix the fixture".to_string(),
		model: "cheap".to_string(),
		max_turns: 12,
		max_tokens: Some(1000),
		max_cost_usd: 0.1,
		allowed_paths: vec!["src/lib.rs".to_string()],
	}
}

#[test]
fn maps_manifest_without_treating_missing_cost_as_reported() {
	let manifest = json!({
		"status": "completed", "model": "tencent/hy4-flash", "summary": "fixed",
		"elapsed_ms": 42, "turns_used": 2, "max_turns": 12,
		"tokens_used": 100, "prompt_tokens": 80, "completion_tokens": 20,
		"cost_usd": 0.0, "cost_reported": false, "retries": 1,
		"structured": {"status": "blocked", "summary": "could not verify"},
		"stop_reason": "completed"
	});
	let telemetry = telemetry_from_manifest(&request(), &manifest);
	assert_eq!(telemetry.structured_status.as_deref(), Some("blocked"));
	assert!(!telemetry.cost_reported);
	assert_eq!(telemetry.cost_usd, 0.0);
	assert_eq!(telemetry.retries, 1);
}

#[test]
fn maps_completed_lifecycle_to_structured_complete() {
	let manifest = json!({
		"schema_version": 1,
		"status": "completed",
		"summary": "done",
		"structured": {"status": "complete"},
		"telemetry": {"turns_used": 2, "max_turns": 8, "elapsed_ms": 3}
	});
	let telemetry = telemetry_from_manifest(&request(), &manifest);
	assert!(telemetry.completed());
	assert_eq!(telemetry.structured_status.as_deref(), Some("complete"));
}

#[test]
fn rejects_invalid_request_before_provider_initialization() {
	let mut invalid = request();
	invalid.max_turns = 0;
	let runtime = tokio::runtime::Builder::new_current_thread()
		.enable_all()
		.build()
		.unwrap();
	let telemetry = runtime.block_on(execute_agent_request(invalid));
	assert_eq!(telemetry.status, "failed");
	assert!(telemetry.error.unwrap().contains("max_turns"));
}

#[test]
fn a_rejected_worker_still_reports_what_it_spent() {
	let record = SubagentRecord {
		id: 42,
		role: "engineer".to_string(),
		model: "tencent/hy4-flash".to_string(),
		prompt: "fix the fixture".to_string(),
		status: "failed".to_string(),
		elapsed_ms: 20_637,
		turns_used: 6,
		max_turns: 40,
		tokens_used: 43_000,
		prompt_tokens: Some(40_000),
		completion_tokens: Some(3_000),
		cached_tokens: 1_200,
		cost_usd: 0.0123,
		cost_reported: true,
		retries: 1,
		error: Some(
			"unverified worker output: current full cargo_verify evidence is TargetedOnly"
				.to_string(),
		),
		..SubagentRecord::default()
	};
	let telemetry = telemetry_from_record(
		&request(),
		&record,
		"unverified worker output: current full cargo_verify evidence is TargetedOnly"
			.to_string(),
	);

	// The worker was rejected, so the trial fails; it is the numbers that must survive.
	assert_eq!(telemetry.status, "failed");
	assert_eq!(telemetry.turns_used, 6);
	assert_eq!(telemetry.tokens_used, 43_000);
	assert_eq!(telemetry.prompt_tokens, Some(40_000));
	assert_eq!(telemetry.completion_tokens, Some(3_000));
	assert_eq!(telemetry.cached_tokens, 1_200);
	assert_eq!(telemetry.cost_usd, 0.0123);
	assert!(telemetry.cost_reported);
	assert_eq!(telemetry.retries, 1);
	assert_eq!(telemetry.elapsed_ms, 20_637);
	assert_eq!(telemetry.stop_reason.as_deref(), Some("failed"));
	assert!(
		telemetry
			.error
			.unwrap()
			.contains("unverified worker output")
	);
}

#[test]
fn only_a_record_this_call_created_is_recovered() {
	let known = BTreeSet::from([7usize]);
	let earlier = SubagentRecord {
		id: 7,
		status: "completed".to_string(),
		..SubagentRecord::default()
	};
	let created = SubagentRecord {
		id: 9,
		status: "failed".to_string(),
		..SubagentRecord::default()
	};

	assert!(newest_unseen_record(vec![earlier.clone()], &known).is_none());
	assert!(newest_unseen_record(Vec::new(), &known).is_none());
	let recovered = newest_unseen_record(vec![earlier, created], &known)
		.expect("the record this call created");
	assert_eq!(recovered.id, 9);
}

#[test]
fn a_call_that_registered_nothing_reports_no_spend() {
	let telemetry = failed_telemetry(&request(), "provider unreachable".to_string());
	assert_eq!(telemetry.status, "failed");
	assert_eq!(telemetry.turns_used, 0);
	assert_eq!(telemetry.tokens_used, 0);
	assert!(!telemetry.cost_reported);
	assert_eq!(telemetry.stop_reason.as_deref(), Some("error"));
}
