use std::io::Cursor;

use super::*;

#[test]
fn parse_cli_payload_missing_args() {
	let args: Vec<String> = vec![];
	let err = parse_cli_payload(&args).unwrap_err();
	assert!(err.contains("missing payload argument"));
}

#[test]
fn parse_cli_payload_extra_args() {
	let args = vec!["{}".to_string(), "extra".to_string()];
	let err = parse_cli_payload(&args).unwrap_err();
	assert!(err.contains("unexpected extra arguments"));
}

#[test]
fn parse_cli_payload_direct_string() {
	let args = vec![r#"{"action": "health"}"#.to_string()];
	let payload = parse_cli_payload(&args).unwrap();
	assert_eq!(payload, r#"{"action": "health"}"#);
}

#[test]
fn parse_cli_payload_empty_string() {
	let args = vec!["   ".to_string()];
	let err = parse_cli_payload(&args).unwrap_err();
	assert!(err.contains("empty JSON payload argument"));
}

#[test]
fn parse_cli_payload_stdin_reader() {
	let mut cursor = Cursor::new(r#"  {"action": "health"}  "#);
	let res = parse_cli_payload_from_reader(&mut cursor).unwrap();
	assert_eq!(res, r#"{"action": "health"}"#);
}

#[test]
fn parse_cli_payload_stdin_empty() {
	let mut cursor = Cursor::new("   \n\t  ");
	let err = parse_cli_payload_from_reader(&mut cursor).unwrap_err();
	assert!(err.contains("empty JSON payload from stdin"));
}

#[tokio::test]
async fn execute_headless_invalid_json() {
	let (out, ok) = execute_headless_str("not a json").await;
	assert!(!ok);
	let val: Value = serde_json::from_str(&out).expect("must produce valid JSON output");
	assert!(val.get("error").is_some());
	assert!(val["error"].as_str().unwrap().contains("invalid JSON"));
}

#[tokio::test]
async fn execute_headless_non_object() {
	let (out, ok) = execute_headless_str("[1, 2, 3]").await;
	assert!(!ok);
	let val: Value = serde_json::from_str(&out).expect("must produce valid JSON output");
	assert_eq!(val["error"], "JSON payload must be an object");
}

#[tokio::test]
async fn execute_headless_missing_action() {
	let (out, ok) = execute_headless_str("{}").await;
	assert!(!ok);
	let val: Value = serde_json::from_str(&out).expect("must produce valid JSON output");
	assert!(
		val["error"]
			.as_str()
			.unwrap()
			.contains("missing or invalid `action`")
	);
}

#[tokio::test]
async fn reject_live_runtime_dispatch() {
	let (out, ok) =
		execute_headless_str(r#"{"action": "dispatch", "convoy_id": "c-1"}"#).await;
	assert!(!ok);
	let val: Value = serde_json::from_str(&out).expect("valid JSON error");
	assert_eq!(val["action"], "dispatch");
	assert_eq!(val["requires_live_runtime"], true);
	assert!(
		val["error"]
			.as_str()
			.unwrap()
			.contains("requires a live runtime")
	);
}

#[tokio::test]
async fn reject_live_runtime_refinery() {
	let (out, ok) =
		execute_headless_str(r#"{"action": "refinery", "convoy_id": "c-1"}"#).await;
	assert!(!ok);
	let val: Value = serde_json::from_str(&out).expect("valid JSON error");
	assert_eq!(val["action"], "refinery");
	assert_eq!(val["requires_live_runtime"], true);
	assert!(
		val["error"]
			.as_str()
			.unwrap()
			.contains("requires a live runtime")
	);
}

#[tokio::test]
async fn reject_live_runtime_resolve_escalation() {
	let (out, ok) = execute_headless_str(
		r#"{"action": "resolve_escalation", "escalation_id": 1, "resolution": "fix"}"#,
	)
	.await;
	assert!(!ok);
	let val: Value = serde_json::from_str(&out).expect("valid JSON error");
	assert_eq!(val["action"], "resolve_escalation");
	assert_eq!(val["requires_live_runtime"], true);
	assert!(
		val["error"]
			.as_str()
			.unwrap()
			.contains("requires a live runtime")
	);

	// Also check "resolve" alias
	let (out, ok) = execute_headless_str(r#"{"action": "resolve"}"#).await;
	assert!(!ok);
	let val: Value = serde_json::from_str(&out).expect("valid JSON error");
	assert_eq!(val["action"], "resolve");
	assert_eq!(val["requires_live_runtime"], true);
}

#[tokio::test]
async fn reject_live_runtime_create_with_dispatch() {
	// Omitted dispatch defaults to true, so should be rejected
	let (out, ok) = execute_headless_str(
		r#"{"action": "create", "title": "T", "goal": "G", "tasks": []}"#,
	)
	.await;
	assert!(!ok);
	let val: Value = serde_json::from_str(&out).expect("valid JSON error");
	assert_eq!(val["action"], "create");
	assert_eq!(val["requires_live_runtime"], true);
	assert!(
		val["error"]
			.as_str()
			.unwrap()
			.contains("requires a live runtime")
	);

	// Explicit dispatch: true should also be rejected
	let (out, ok) = execute_headless_str(
		r#"{"action": "create", "title": "T", "goal": "G", "dispatch": true, "tasks": []}"#,
	)
	.await;
	assert!(!ok);
	let val: Value = serde_json::from_str(&out).expect("valid JSON error");
	assert_eq!(val["requires_live_runtime"], true);
}

#[tokio::test]
async fn reject_live_runtime_formula_with_dispatch() {
	let (out, ok) = execute_headless_str(
		r#"{"action": "formula", "title": "T", "goal": "G", "formula": "bug-hunt-fix"}"#,
	)
	.await;
	assert!(!ok);
	let val: Value = serde_json::from_str(&out).expect("valid JSON error");
	assert_eq!(val["action"], "formula");
	assert_eq!(val["requires_live_runtime"], true);
}

#[tokio::test]
async fn reject_unsupported_action() {
	let (out, ok) = execute_headless_str(r#"{"action": "hack_the_planet"}"#).await;
	assert!(!ok);
	let val: Value = serde_json::from_str(&out).expect("valid JSON error");
	assert_eq!(val["action"], "hack_the_planet");
	assert!(
		val["error"]
			.as_str()
			.unwrap()
			.contains("unsupported or unknown")
	);
}

#[tokio::test]
async fn allowlist_formulas() {
	let (out, ok) = execute_headless_str(r#"{"action": "formulas"}"#).await;
	assert!(ok, "formulas must succeed: {out}");
	let val: Value = serde_json::from_str(&out).expect("valid JSON array");
	assert!(val.is_array());
	let arr = val.as_array().unwrap();
	assert!(!arr.is_empty());
	assert!(arr.iter().any(|f| f["name"] == "recon-plan-execute"));
}

#[tokio::test]
async fn memory_only_health_returns_structured_error() {
	let (out, ok) = execute_headless_str(r#"{"action": "health"}"#).await;
	assert!(!ok);
	let val: Value = serde_json::from_str(&out).expect("valid JSON object");
	assert_eq!(val["action"], "health");
	assert!(val["error"].as_str().unwrap().contains("MEMORY-ONLY"));
}

#[tokio::test]
async fn memory_only_list_returns_structured_error() {
	let (out, ok) = execute_headless_str(r#"{"action": "list"}"#).await;
	assert!(!ok);
	let val: Value = serde_json::from_str(&out).expect("valid JSON array");
	assert_eq!(val["action"], "list");
	assert!(val["error"].as_str().unwrap().contains("MEMORY-ONLY"));
}

#[tokio::test]
async fn memory_only_config_returns_structured_error() {
	let (out, ok) = execute_headless_str(r#"{"action": "config"}"#).await;
	assert!(!ok);
	let val: Value = serde_json::from_str(&out).expect("valid JSON object");
	assert_eq!(val["action"], "config");
	assert!(val["error"].as_str().unwrap().contains("MEMORY-ONLY"));
}

#[tokio::test]
async fn memory_only_scheduler_alias_returns_structured_error() {
	let (out, ok) = execute_headless_str(r#"{"action": "scheduler"}"#).await;
	assert!(!ok);
	let val: Value = serde_json::from_str(&out).expect("valid JSON object");
	assert_eq!(val["action"], "scheduler");
	assert!(val["error"].as_str().unwrap().contains("MEMORY-ONLY"));
}

#[tokio::test]
async fn memory_only_create_with_dispatch_false_returns_structured_error() {
	let payload = json!({
		"action": "create",
		"title": "Headless Test Convoy",
		"goal": "Test offline creation",
		"dispatch": false,
		"tasks": [
			{
				"id": "t1",
				"title": "Offline Task",
				"prompt": "Just testing"
			}
		]
	});
	let (out, ok) = execute_headless_str(&payload.to_string()).await;
	assert!(!ok);
	let val: Value = serde_json::from_str(&out).expect("valid JSON");
	assert_eq!(val["action"], "create");
	assert!(val["error"].as_str().unwrap().contains("MEMORY-ONLY"));
}

#[tokio::test]
async fn memory_only_formula_with_dispatch_false_returns_structured_error() {
	let payload = json!({
		"action": "formula",
		"title": "Headless Formula Convoy",
		"goal": "Test offline formula expansion",
		"formula": "recon-plan-execute",
		"dispatch": false
	});
	let (out, ok) = execute_headless_str(&payload.to_string()).await;
	assert!(!ok);
	let val: Value = serde_json::from_str(&out).expect("valid JSON");
	assert_eq!(val["action"], "formula");
	assert!(val["error"].as_str().unwrap().contains("MEMORY-ONLY"));
}

#[tokio::test]
async fn memory_only_show_returns_structured_error() {
	let (out, ok) =
		execute_headless_str(r#"{"action": "show", "convoy_id": "nonexistent-123"}"#).await;
	assert!(!ok);
	let val: Value = serde_json::from_str(&out).expect("valid JSON");
	assert_eq!(val["action"], "show");
	assert!(val["error"].as_str().unwrap().contains("MEMORY-ONLY"));
}

#[tokio::test]
async fn stdout_contains_exactly_one_json_value() {
	// Run multiple actions and verify each outputs exactly one parseable JSON value
	for raw in &[
		r#"{"action": "formulas"}"#,
		r#"{"action": "dispatch"}"#,
		r#"{"not_even_action": 1}"#,
		r#"invalid"#,
	] {
		let (out, _) = execute_headless_str(raw).await;
		// Deserializing with serde_json::Deserializer to check stream ends after 1 value
		let mut stream = serde_json::Deserializer::from_str(&out).into_iter::<Value>();
		let first = stream.next().expect("must yield one value");
		assert!(first.is_ok(), "yielded valid value");
		assert!(
			stream.next().is_none(),
			"stream must not contain second value"
		);
	}
}

#[tokio::test]
async fn run_cli_async_empty_args_fails() {
	let code = run_swarm_cli_async(&[]).await;
	assert_eq!(code, ExitCode::FAILURE);
}

#[tokio::test]
async fn run_cli_async_help_succeeds() {
	let code = run_swarm_cli_async(&["--help".to_string()]).await;
	assert_eq!(code, ExitCode::SUCCESS);
	let code_short = run_swarm_cli_async(&["-h".to_string()]).await;
	assert_eq!(code_short, ExitCode::SUCCESS);
}

#[tokio::test]
async fn run_cli_async_extra_args_fails() {
	let code = run_swarm_cli_async(&["{}".to_string(), "extra".to_string()]).await;
	assert_eq!(code, ExitCode::FAILURE);
}

#[tokio::test]
async fn run_cli_async_invalid_json_fails() {
	let code = run_swarm_cli_async(&["{bad json".to_string()]).await;
	assert_eq!(code, ExitCode::FAILURE);
}

#[tokio::test]
async fn run_cli_async_non_object_fails() {
	let code = run_swarm_cli_async(&["[1,2,3]".to_string()]).await;
	assert_eq!(code, ExitCode::FAILURE);
}

#[tokio::test]
async fn run_cli_async_formulas_succeeds() {
	let code = run_swarm_cli_async(&[r#"{"action": "formulas"}"#.to_string()]).await;
	assert_eq!(code, ExitCode::SUCCESS);
}

#[tokio::test]
async fn run_cli_async_dispatch_rejected() {
	let code = run_swarm_cli_async(&[r#"{"action": "dispatch"}"#.to_string()]).await;
	assert_eq!(code, ExitCode::FAILURE);
}

#[tokio::test]
async fn headless_scheduler_controls_require_live_runtime() {
	for operation in ["pause", "resume", "start"] {
		let payload = json!({
			"action": "scheduler",
			"scheduler_action": operation,
			"convoy_id": "convoy-1"
		});
		let (out, ok) = execute_headless_str(&payload.to_string()).await;
		assert!(!ok, "{operation} unexpectedly succeeded: {out}");
		let value: Value = serde_json::from_str(&out).expect("valid JSON error");
		assert_eq!(value["action"], "scheduler");
		assert_eq!(value["requires_live_runtime"], true);
		assert!(value["error"].as_str().unwrap().contains(operation));
		assert!(value["error"].as_str().unwrap().contains("process-local"));
	}
}

#[tokio::test]
async fn headless_rejects_invalid_scheduler_actions_before_dispatch() {
	for scheduler_action in [json!("bogus"), json!(""), json!(7)] {
		let payload = json!({"action": "scheduler", "scheduler_action": scheduler_action});
		let (out, ok) = execute_headless_str(&payload.to_string()).await;
		assert!(!ok);
		let value: Value = serde_json::from_str(&out).expect("valid JSON error");
		assert_eq!(value["action"], "scheduler");
		assert!(value.get("requires_live_runtime").is_none());
		assert!(
			value["error"]
				.as_str()
				.unwrap()
				.contains("scheduler_action")
		);
	}
}

#[test]
fn offline_scheduler_status_reports_the_durable_pause_flag() {
	let native = json!({
		"action": "scheduler",
		"scheduler_action": "status",
		"scope": "process-local",
		"convoys": [{
			"convoy_id": "convoy-1",
			"state": "paused",
			"task_counts": {"total": 2, "pending": 1, "completed": 1}
		}]
	});
	let offline = offline_scheduler_status(native);
	assert_eq!(offline["scope"], "offline-durable");
	assert_eq!(offline["process_local_state_observed"], false);
	// The pause flag is durable, so a short-lived process reads the real state rather than
	// refusing to claim one it can see.
	assert_eq!(offline["convoys"][0]["state"], "paused");
	assert_eq!(offline["convoys"][0]["task_counts"]["total"], 2);
	assert!(
		offline["note"]
			.as_str()
			.unwrap()
			.contains("durable pause flag")
	);
}
