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
