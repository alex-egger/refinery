//! Tests for the dispatch of a swarm action.

use std::sync::atomic::{AtomicUsize, Ordering};

use rig::tool::Tool;
use serde_json::json;

use super::super::SwarmOrchestrate;
use super::*;
use crate::contract::{EvidenceKind, EvidenceReceipt};
use crate::convoy::{
	ConvoyTaskSpec, EscalationInput, create_convoy, list_convoys, list_escalations,
	record_escalation, state::set_test_store_mode, try_update_convoy_task,
};
use refinery_base::swarm_config_snapshot;
use refinery_tools::workspace::{SwarmTaskContext, with_task_workspace};

const CREATE_TITLE: &str = "dispatch-preflight-create-sentinel";
const CONFIG_SENTINEL: &str = "dispatch-preflight-config-sentinel";

#[test]
fn schema_advertises_health_action() {
	let schema = SwarmOrchestrate.parameters();
	let actions = schema["properties"]["action"]["enum"]
		.as_array()
		.expect("action enum");
	assert!(actions.contains(&json!("health")));
	assert!(SwarmOrchestrate.description().contains("health"));
}

#[tokio::test]
async fn memory_only_create_is_rejected_before_a_convoy_is_added() {
	set_test_store_mode(false);
	assert!(!list_convoys().iter().any(|c| c.title == CREATE_TITLE));

	let error = handle_swarm_orchestrate(args(json!({
		"action": "create",
		"title": CREATE_TITLE,
		"goal": "preflight regression",
		"dispatch": false,
		"tasks": [{"id": "t", "title": "Task", "prompt": "do it"}]
	})))
	.await
	.unwrap_err();
	assert!(error.to_string().contains("MEMORY-ONLY"), "{error}");
	assert!(
		!list_convoys().iter().any(|c| c.title == CREATE_TITLE),
		"create side effect escaped preflight"
	);
}

#[tokio::test]
async fn memory_only_config_is_rejected_before_global_config_changes() {
	set_test_store_mode(false);
	let before = swarm_config_snapshot();
	assert!(
		!before
			.mayor_mcp_allowlist
			.iter()
			.any(|entry| entry == CONFIG_SENTINEL)
	);

	let error = handle_swarm_orchestrate(args(json!({
		"action": "config",
		"max_depth": 7,
		"mayor_mcp_allowlist": [CONFIG_SENTINEL]
	})))
	.await
	.unwrap_err();
	assert!(error.to_string().contains("MEMORY-ONLY"), "{error}");
	assert_eq!(
		swarm_config_snapshot(),
		before,
		"config side effect escaped preflight"
	);
}

#[tokio::test]
async fn sticky_preflight_error_rejects_config_without_changing_it() {
	let before = swarm_config_snapshot();
	let sticky = sample_health(true, 2, Some("snapshot disk full"));

	let error = handle_with_health(
		args(json!({
			"action": "config",
			"mayor_mcp_allowlist": [CONFIG_SENTINEL]
		})),
		|| sticky.clone(),
	)
	.await
	.unwrap_err();
	assert!(error.to_string().contains("snapshot disk full"), "{error}");
	assert_eq!(
		swarm_config_snapshot(),
		before,
		"sticky error did not gate config"
	);
}

/// A mode that the config actually changes asks the session loop to build the agent again, so
/// the Mayor contract arrives (or leaves) the preamble at the switch; a config that names the
/// mode it is already in asks for nothing.
#[tokio::test]
async fn a_mode_change_asks_for_a_rebuild_and_unchanged_mode_does_not() {
	let original = swarm_config_snapshot().mode;
	let target = match original {
		refinery_base::OrchestratorMode::Mayor => "standard",
		refinery_base::OrchestratorMode::Standard => "mayor",
	};
	assert!(
		!crate::take_agent_rebuild_request(),
		"a stale rebuild request was left over"
	);

	handle_with_health(args(json!({ "action": "config", "mode": target })), || {
		sample_health(true, 0, None)
	})
	.await
	.expect("config applies");
	assert!(
		crate::take_agent_rebuild_request(),
		"the switch asks for the agent to be built again"
	);
	assert!(
		!crate::take_agent_rebuild_request(),
		"the request is taken once"
	);

	handle_with_health(args(json!({ "action": "config", "mode": target })), || {
		sample_health(true, 0, None)
	})
	.await
	.expect("config applies again");
	assert!(
		!crate::take_agent_rebuild_request(),
		"the same mode again is not a change"
	);

	// Back the way the test found it; a direct snapshot write does not go through `apply`,
	// so it sets no rebuild request.
	refinery_base::update_swarm_config(|config| config.mode = original);
}

#[tokio::test]
async fn non_json_output_uses_health_read_after_the_action() {
	let before = sample_health(true, 2, None);
	let after = sample_health(true, 9, None);
	let reads = AtomicUsize::new(0);

	let output = handle_with_health(args(json!({ "action": "formulas" })), || {
		if reads.fetch_add(1, Ordering::SeqCst) == 0 {
			before.clone()
		} else {
			after.clone()
		}
	})
	.await
	.expect("read-only formulas action");

	assert_eq!(
		reads.load(Ordering::SeqCst),
		2,
		"health must be read before and after"
	);
	assert!(output.ends_with(&after.line()), "{output}");
	assert!(!output.contains(&before.line()), "{output}");
}

#[tokio::test]
async fn failure_recorded_during_action_is_surfaced_with_action_error() {
	let before = sample_health(true, 0, None);
	let after = sample_health(true, 1, Some("snapshot write rejected"));
	let reads = AtomicUsize::new(0);

	let error = handle_with_health(
		args(json!({
			"action": "show",
			"convoy_id": "dispatch-postflight-missing"
		})),
		|| {
			if reads.fetch_add(1, Ordering::SeqCst) == 0 {
				before.clone()
			} else {
				after.clone()
			}
		},
	)
	.await
	.unwrap_err();

	assert_eq!(reads.load(Ordering::SeqCst), 2);
	assert!(error.to_string().contains("unknown convoy"), "{error}");
	assert!(
		error.to_string().contains("snapshot write rejected"),
		"{error}"
	);
}

#[tokio::test]
async fn compact_show_excludes_detail_and_summary_only_false_restores_it() {
	set_test_store_mode(false);
	let spec = ConvoyTaskSpec {
		id: "t1".into(),
		title: "Compact task".into(),
		prompt: "SECRET_PROMPT_BODY".into(),
		touch_paths: vec!["src/t1.rs".into()],
		..Default::default()
	};
	let convoy = create_convoy("Compact detail", "goal", vec![spec]).expect("convoy fixture");
	let _ = try_update_convoy_task(&convoy.id, "t1", |task| {
		task.artifact_summary = Some("SECRET_ARTIFACT_TRANSCRIPT\nmore".into());
		task.evidence.push(EvidenceReceipt::new(
			EvidenceKind::WorkerReport,
			&convoy.id,
			"t1",
			1,
			None,
			None,
			None,
			"SECRET_EVIDENCE_DETAIL_LOG",
		));
		task.refinery_retries = 7;
	});

	let compact = handle_action(args(json!({
		"action": "show",
		"convoy_id": convoy.id,
		"json_output": true
	})))
	.await
	.expect("compact show");
	assert!(compact.contains("\"prompt_chars\": 18"), "{compact}");
	assert!(compact.contains("\"evidence_count\": 1"), "{compact}");
	assert!(!compact.contains("SECRET_PROMPT_BODY"), "{compact}");
	assert!(!compact.contains("SECRET_EVIDENCE_DETAIL_LOG"), "{compact}");
	assert!(!compact.contains("\"detail\""), "{compact}");
	assert!(!compact.contains("refinery_retries"), "{compact}");
	let envelope: Value = serde_json::from_str(&compact).expect("compact JSON envelope");
	assert_eq!(envelope["view"], "compact");
	assert_eq!(envelope["convoy"]["tasks"][0]["prompt_chars"], 18);
	assert_eq!(
		envelope["convoy"]["tasks"][0]["artifact_summary"],
		"SECRET_ARTIFACT_TRANSCRIPT"
	);
	assert!(!compact.contains("refinery_retries"), "{compact}");
	let envelope: Value = serde_json::from_str(&compact).expect("compact JSON envelope");
	assert_eq!(envelope["view"], "compact");
	assert_eq!(
		envelope["convoy"]["tasks"][0]["evidence_last_kind"],
		"worker_report"
	);

	let full = handle_action(args(json!({
		"action": "show",
		"convoy_id": convoy.id,
		"json_output": true,
		"summary_only": false
	})))
	.await
	.expect("full show");
	assert!(full.contains("SECRET_PROMPT_BODY"), "{full}");
	assert!(full.contains("SECRET_EVIDENCE_DETAIL_LOG"), "{full}");
	assert!(full.contains("SECRET_ARTIFACT_TRANSCRIPT"), "{full}");
	assert!(full.contains("refinery_retries"), "{full}");
}

#[test]
fn status_reports_dirty_host_fixture_and_does_not_claim_landing() {
	use std::fs;

	use crate::worktree::tests::init_temp_git_repo;

	let (repo_root, crate_dir) = init_temp_git_repo(None);
	let dirty_path = crate_dir.join("uncommitted_fixture.txt");
	fs::write(&dirty_path, "work in progress").expect("dirty fixture");

	let facts = read_host_git_facts(&crate_dir, &[]);
	let json_args = args(json!({ "action": "status", "json_output": true }));
	let output =
		render_status(&json_args, facts, &[], convoy_action_counts(&[])).expect("status JSON");
	let value: Value = serde_json::from_str(&output).expect("valid status JSON");
	assert_eq!(value["view"], "compact");
	assert_eq!(value["host"]["dirty"], true);
	assert_eq!(value["host"]["landing_state"], "present_but_uncommitted");
	assert_eq!(value["host"]["clean_verified"], false);
	assert!(
		value["host"]["untracked_paths"]
			.as_array()
			.is_some_and(|paths| paths
				.iter()
				.any(|p| p.as_str() == Some("uncommitted_fixture.txt"))),
		"{output}"
	);
	assert!(
		value["recommended_next_action"]
			.as_str()
			.is_some_and(|next| next.contains("Commit or stash"))
	);

	let human_args = args(json!({ "action": "status" }));
	let human = render_status(
		&human_args,
		read_host_git_facts(&crate_dir, &[]),
		&[],
		convoy_action_counts(&[]),
	)
	.expect("status human");
	assert!(human.contains("dirty=true"), "{human}");
	assert!(
		human.contains("untracked: uncommitted_fixture.txt"),
		"{human}"
	);
	assert!(human.contains("Next: "), "{human}");

	fs::remove_file(&dirty_path).expect("clean fixture");
	let clean = render_status(
		&json_args,
		read_host_git_facts(&crate_dir, &[]),
		&[],
		convoy_action_counts(&[]),
	)
	.expect("clean status JSON");
	let clean_value: Value = serde_json::from_str(&clean).expect("valid clean status JSON");
	assert_eq!(
		clean_value["host"]["landing_state"],
		"clean_main_unverified"
	);
	assert_ne!(clean_value["host"]["landing_state"], "landed");
	let _ = fs::remove_dir_all(&repo_root);
}

/// An escalation to resolve, raised by task `raiser` with no convoy behind it: resolving it
/// touches the store and nothing else.
fn an_escalation_raised_by(raiser: usize) -> usize {
	record_escalation(EscalationInput {
		subagent_id: Some(raiser),
		convoy_id: None,
		convoy_task_id: None,
		branch: None,
		summary: "blocked on the reviewer's answer".to_string(),
		details: "the fixture escalation".to_string(),
		options: vec!["wait for another lead".to_string()],
	})
	.id
}

/// The task context of a lead, the way delegation installs it.
fn a_lead(task_id: usize) -> SwarmTaskContext {
	let mut ctx = SwarmTaskContext::new_root(1, 4);
	ctx.task_id = Some(task_id);
	ctx
}

/// A lead that raised an escalation may not settle it: being able to resolve its own blocker
/// would make the escalation a suggestion.
#[tokio::test]
async fn the_lead_that_raised_an_escalation_cannot_resolve_it() {
	let id = an_escalation_raised_by(7);
	with_task_workspace(a_lead(7), async {
		let error = escalations::resolve(&args(json!({
			"action": "resolve_escalation",
			"escalation_id": id,
			"resolution": "call it done"
		})))
		.await
		.expect_err("the raiser is refused");
		assert!(
			error
				.to_string()
				.contains("may not resolve its own escalation"),
			"{error}"
		);
	})
	.await;
	let record = list_escalations(false)
		.into_iter()
		.find(|record| record.id == id)
		.expect("the escalation is still there");
	assert!(
		!record.resolved,
		"the refusal must not settle the escalation"
	);
}

#[tokio::test]
async fn another_lead_resolves_the_escalation() {
	let id = an_escalation_raised_by(7);
	with_task_workspace(a_lead(8), async {
		let output = escalations::resolve(&args(json!({
			"action": "resolve_escalation",
			"escalation_id": id,
			"resolution": "the reviewer answered: go on"
		})))
		.await
		.expect("another lead resolves it");
		assert!(output.contains("Resolved escalation"), "{output}");
	})
	.await;
}

#[tokio::test]
async fn the_interactive_root_resolves_any_escalation() {
	let id = an_escalation_raised_by(7);
	// No task context stands behind this caller: it is the user's own session.
	let output = escalations::resolve(&args(json!({
		"action": "resolve_escalation",
		"escalation_id": id,
		"resolution": "the user answers it here"
	})))
	.await
	.expect("the interactive root resolves it");
	assert!(output.contains("Resolved escalation"), "{output}");
}

/// The health report is the one answer that runs with no durable store under it: it reports
/// the state it can see and says which parts need the repository and are skipped. A sticky
/// write error stays fatal for it, as for every action.
#[tokio::test]
async fn memory_only_health_answers_and_says_what_is_skipped() {
	set_test_store_mode(false);

	// The facade that carries the report answers JSON, so the report is judged in its JSON
	// shape, as a caller of `refinery swarm --headless` reads it.
	let output = handle_swarm_orchestrate(args(json!({
		"action": "health",
		"json_output": true
	})))
	.await
	.unwrap_or_else(|error| panic!("the health report runs everywhere: {error}"));
	assert!(output.contains("\"durable\": false"), "{output}");
	assert!(output.contains("skipped"), "{output}");
	assert!(output.contains("repository"), "{output}");

	// A sticky write error is fatal for every action, the health report included.
	let sticky = sample_health(true, 2, Some("snapshot disk full"));
	let error = handle_with_health(args(json!({ "action": "health" })), || sticky.clone())
		.await
		.unwrap_err();
	assert!(error.to_string().contains("snapshot disk full"), "{error}");
}
