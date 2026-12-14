use serde_json::json;

use super::*;

fn request() -> AgentRequest {
	AgentRequest {
		schema_version: LAB_AGENT_REQUEST_VERSION,
		prompt: "fix the fixture".to_string(),
		model: "cheap".to_string(),
		max_turns: 12,
		max_tokens: Some(1000),
		max_cost_usd: 0.1,
		allowed_paths: vec!["src/lib.rs".to_string()],
		timeout_secs: 0,
		topology: None,
		leave_out: None,
		keep_only: None,
	}
}

#[test]
fn an_old_request_version_is_refused_and_the_current_one_carries_a_topology() {
	for stale in [1, 2] {
		let mut old = request();
		old.schema_version = stale;
		let error = old.validate().unwrap_err();
		assert!(error.to_string().contains("version"), "{error}");
	}

	let mut convoy = request();
	convoy.topology = Some(CandidateTopology {
		lead_role: "lead".to_string(),
		worker_role: "engineer".to_string(),
		worker_model: "cheap".to_string(),
		depth: 2,
	});
	convoy.validate().unwrap_or_else(|error| {
		panic!("a current request with a topology validates: {error}")
	});
	assert_eq!(convoy.topology.as_ref().map(|t| t.depth), Some(2));
}

#[test]
fn a_request_with_an_unknown_convoy_role_is_refused_before_any_provider_work() {
	let mut convoy = request();
	convoy.topology = Some(CandidateTopology {
		lead_role: "not-a-role".to_string(),
		worker_role: "engineer".to_string(),
		worker_model: "cheap".to_string(),
		depth: 2,
	});
	let error = convoy.validate().unwrap_err();
	assert!(error.to_string().contains("lead_role"), "{error}");
}

#[test]
fn a_topology_carried_over_json_round_trips_exactly() {
	let mut convoy = request();
	convoy.timeout_secs = 300;
	convoy.topology = Some(CandidateTopology {
		lead_role: "lead".to_string(),
		worker_role: "polecat".to_string(),
		worker_model: "glm".to_string(),
		depth: 3,
	});
	let encoded = serde_json::to_string(&convoy).unwrap();
	let decoded: AgentRequest = serde_json::from_str(&encoded).unwrap();
	assert_eq!(decoded, convoy);
	// A request without a topology must still parse: the single worker keeps working.
	let bare: AgentRequest =
		serde_json::from_str(&serde_json::to_string(&request()).unwrap()).unwrap();
	assert!(bare.topology.is_none());
	assert_eq!(bare.timeout_secs, 0);
}

#[test]
fn a_request_whose_switches_name_an_unknown_tool_is_refused_before_any_provider_work() {
	let mut switched = request();
	switched.leave_out = Some(vec!["grep".to_string(), "not_a_tool".to_string()]);
	let error = switched.validate().unwrap_err();
	assert!(error.to_string().contains("not_a_tool"), "{error}");

	let mut both = request();
	both.leave_out = Some(vec!["grep".to_string()]);
	both.keep_only = Some(vec!["read_file".to_string()]);
	let error = both.validate().unwrap_err();
	assert!(error.to_string().contains("one of them"), "{error}");

	// A well-formed request installs its switches and nothing else: with none named, the run
	// is unswitched.
	install_request_switches(&request()).unwrap();
	assert_eq!(
		refinery_toolpack::switches::apply(vec!["grep".to_string()]),
		vec!["grep".to_string()]
	);
	let mut left_out = request();
	left_out.leave_out = Some(vec!["grep".to_string()]);
	install_request_switches(&left_out).unwrap();
	assert!(
		refinery_toolpack::switches::apply(vec!["grep".to_string()]).is_empty(),
		"grep survived a run that left it out"
	);
	refinery_toolpack::switches::set(None);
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
