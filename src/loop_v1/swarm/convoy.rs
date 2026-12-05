//! No external database: Git branches and commits hold code state, while a versioned JSON
//! snapshot under `<git-common-dir>/loop/convoys.json` holds Convoy DAG state and escalations.
//! The write guard persists every mutation atomically before it becomes visible in memory.
//! [`ConvoyStore`] coordinates dependency waves (`depends_on`), file-scope overlap serialization
//! (`touch_paths`), upstream artifact summaries, and structured subagent escalations.

mod escalations;
mod ops;
mod prompt;
pub(super) mod state;
mod types;
mod validation;

#[allow(unused_imports)]
pub use escalations::{
	list_escalations, record_assignment_escalation, record_escalation,
	record_escalation_checked, resolve_escalation,
};
#[allow(unused_imports)]
pub use ops::{
	claim_ready_wave, collect_refinery_candidates, create_convoy, current_assignment_task,
	current_convoy_task, get_convoy, list_convoys, try_update_convoy_task, update_convoy_task,
	update_current_assignment_task, update_current_convoy_task,
	update_current_convoy_task_for_subagent,
};
pub use prompt::compose_convoy_task_prompt;
#[allow(unused_imports)]
pub use types::{
	Convoy, ConvoyAssignment, ConvoyTask, ConvoyTaskHistory, ConvoyTaskSpec, ConvoyTaskStatus,
	ConvoyUpdateRejected, EscalationRecord,
};
pub use validation::{touch_paths_overlap, validate_convoy_specs};

#[cfg(test)]
mod tests {
	use super::*;
	use crate::loop_v1::swarm::{
		MAX_SWARM_DEPTH_CEILING, SwarmRole,
		contract::{AutonomyEnvelope, TaskContract},
	};

	fn role_spec(id: &str, role: Option<&str>) -> ConvoyTaskSpec {
		ConvoyTaskSpec {
			id: id.into(),
			title: id.into(),
			prompt: format!("task {id}"),
			role: role.map(str::to_string),
			depends_on: vec![],
			touch_paths: vec![],
			acceptance_filter: None,
			model: None,
			max_turns: None,
			contract: None,
			autonomy: None,
			tool_policy: None,
		}
	}

	#[test]
	fn create_materializes_contract_and_defaults_and_rejects_invalid_autonomy() {
		let mut spec = role_spec("explicit", None);
		spec.title = "Explicit title".into();
		spec.acceptance_filter = Some("focus_test".into());
		spec.contract = Some(TaskContract {
			objective: "Ship the fix".into(),
			acceptance: vec!["cargo check green".into()],
			manual_landing: false,
		});
		spec.autonomy = Some(AutonomyEnvelope {
			max_depth: 2,
			may_delegate: false,
			max_turns: Some(7),
		});
		let convoy = create_convoy("Explicit contract", "goal", vec![spec])
			.expect("valid explicit envelope");
		let task = &convoy.tasks[0];
		assert_eq!(
			task.contract.as_ref().expect("contract").objective,
			"Ship the fix"
		);
		assert_eq!(task.autonomy.expect("autonomy").max_depth, 2);
		assert!(task.evidence.is_empty());

		let mut legacy = role_spec("legacy", None);
		legacy.title = "Legacy title".into();
		legacy.acceptance_filter = Some("legacy_test".into());
		let convoy =
			create_convoy("Legacy contract", "goal", vec![legacy]).expect("legacy spec");
		let task = &convoy.tasks[0];
		let contract = task.contract.as_ref().expect("default contract");
		assert_eq!(contract.objective, "Legacy title");
		assert_eq!(
			contract.acceptance,
			vec!["Pass `cargo_test(filter: \"legacy_test\")`.".to_string()]
		);
		assert_eq!(
			task.autonomy.expect("default autonomy").max_depth,
			MAX_SWARM_DEPTH_CEILING
		);

		let mut invalid = role_spec("invalid", None);
		invalid.autonomy = Some(AutonomyEnvelope {
			max_depth: MAX_SWARM_DEPTH_CEILING + 1,
			..AutonomyEnvelope::default()
		});
		let error = create_convoy("Invalid envelope", "goal", vec![invalid])
			.expect_err("explicit amplification is rejected");
		assert!(error.contains("max_depth"), "{error}");
	}

	#[test]
	fn create_rejects_unknown_role_before_persisting_convoy() {
		let title = "strict-role-rejection";
		let error = create_convoy(
			title,
			"strict creation",
			vec![role_spec("typo", Some("enginer"))],
		)
		.expect_err("unknown role must be rejected");
		assert!(
			error.contains("unknown convoy task role"),
			"unexpected error: {error}"
		);
		assert!(
			error.contains("typo"),
			"error should name the task: {error}"
		);
		assert!(
			list_convoys().iter().all(|c| c.title != title),
			"rejected create must not persist a Convoy"
		);
	}

	#[test]
	fn create_defaults_blank_roles_to_polecat() {
		let convoy = create_convoy(
			"Blank roles",
			"Convoy default",
			vec![role_spec("absent", None), role_spec("empty", Some("   "))],
		)
		.expect("blank roles are valid");
		assert_eq!(convoy.tasks.len(), 2);
		assert!(
			convoy.tasks.iter().all(|t| t.role == SwarmRole::Polecat),
			"omitted and blank roles must both canonicalize to polecat"
		);
	}

	#[test]
	fn create_accepts_canonical_roles_and_all_aliases() {
		let cases = [
			("research", SwarmRole::Research),
			("polecat", SwarmRole::Polecat),
			("engineer", SwarmRole::Polecat),
			("worker", SwarmRole::Polecat),
			("impl", SwarmRole::Polecat),
			("convoy_lead", SwarmRole::ConvoyLead),
			("convoy-lead", SwarmRole::ConvoyLead),
			("lead", SwarmRole::ConvoyLead),
			("planner", SwarmRole::ConvoyLead),
			("rig_lead", SwarmRole::RigLead),
			("rig-lead", SwarmRole::RigLead),
			("epic_lead", SwarmRole::RigLead),
			("architect", SwarmRole::RigLead),
			("analyst", SwarmRole::Analyst),
			("data-analyst", SwarmRole::Analyst),
			("analytics", SwarmRole::Analyst),
			("osint", SwarmRole::Osint),
			("osint-specialist", SwarmRole::Osint),
			("quant", SwarmRole::Quant),
			("defense", SwarmRole::Defense),
			("cyber", SwarmRole::Cyber),
			("drone", SwarmRole::Drone),
			("manufacturing", SwarmRole::Manufacturing),
			("ee", SwarmRole::Hardware),
			("geopolitical", SwarmRole::Geopolitics),
			("attorney", SwarmRole::Legal),
			("controller", SwarmRole::Cfo),
			("financial_analyst", SwarmRole::Quant),
			("finance", SwarmRole::Quant),
		];
		let specs: Vec<ConvoyTaskSpec> = cases
			.iter()
			.copied()
			.enumerate()
			.map(|(i, (raw, _))| role_spec(&format!("task-{i}"), Some(raw)))
			.collect();
		let convoy = create_convoy("Role matrix", "Strict roles", specs).expect("known roles");
		for (task, (raw, expected)) in convoy.tasks.iter().zip(cases.iter()) {
			assert_eq!(task.role, *expected, "role `{raw}`");
		}
	}

	#[test]
	fn dag_validation_rejects_cycles_and_missing_dependencies() {
		let cyclic = vec![
			ConvoyTaskSpec {
				id: "a".into(),
				title: "A".into(),
				prompt: "do A".into(),
				role: Some("polecat".into()),
				depends_on: vec!["b".into()],
				touch_paths: vec![],
				acceptance_filter: None,
				model: None,
				max_turns: None,
				contract: None,
				autonomy: None,
				tool_policy: None,
			},
			ConvoyTaskSpec {
				id: "b".into(),
				title: "B".into(),
				prompt: "do B".into(),
				role: Some("polecat".into()),
				depends_on: vec!["a".into()],
				touch_paths: vec![],
				acceptance_filter: None,
				model: None,
				max_turns: None,
				contract: None,
				autonomy: None,
				tool_policy: None,
			},
		];
		assert!(validate_convoy_specs(&cyclic).is_err());
	}

	#[test]
	fn wave_scheduler_serializes_overlapping_touch_paths_and_unlocks_dependents() {
		let convoy = create_convoy(
			"Wave test",
			"Verify scheduler",
			vec![
				ConvoyTaskSpec {
					id: "scout".into(),
					title: "Scout".into(),
					prompt: "inspect".into(),
					role: Some("research".into()),
					depends_on: vec![],
					touch_paths: vec![],
					acceptance_filter: None,
					model: None,
					max_turns: None,
					contract: None,
					autonomy: None,
					tool_policy: None,
				},
				ConvoyTaskSpec {
					id: "p1".into(),
					title: "Polecat 1".into(),
					prompt: "edit foo".into(),
					role: Some("polecat".into()),
					depends_on: vec!["scout".into()],
					touch_paths: vec!["src/foo.rs".into()],
					acceptance_filter: None,
					model: None,
					max_turns: None,
					contract: None,
					autonomy: None,
					tool_policy: None,
				},
				ConvoyTaskSpec {
					id: "p2_overlap".into(),
					title: "Polecat 2 overlapping".into(),
					prompt: "also edit src".into(),
					role: Some("polecat".into()),
					depends_on: vec!["scout".into()],
					touch_paths: vec!["src".into()],
					acceptance_filter: None,
					model: None,
					max_turns: None,
					contract: None,
					autonomy: None,
					tool_policy: None,
				},
				ConvoyTaskSpec {
					id: "p3_disjoint".into(),
					title: "Polecat 3 disjoint".into(),
					prompt: "edit bar".into(),
					role: Some("polecat".into()),
					depends_on: vec!["scout".into()],
					touch_paths: vec!["tests/bar.rs".into()],
					acceptance_filter: None,
					model: None,
					max_turns: None,
					contract: None,
					autonomy: None,
					tool_policy: None,
				},
			],
		)
		.expect("valid convoy");

		let wave1 = claim_ready_wave(&convoy.id).unwrap();
		assert_eq!(wave1.len(), 1);
		assert_eq!(wave1[0].1.id, "scout");

		update_convoy_task(&convoy.id, "scout", |t| {
			t.status = ConvoyTaskStatus::Completed;
			t.artifact_summary = Some("Found foo at L10".into());
		});

		// `p1` and `p3_disjoint` should launch in parallel, while `p2_overlap` waits because `src` overlaps `src/foo.rs`!
		let wave2 = claim_ready_wave(&convoy.id).unwrap();
		let ids: Vec<&str> = wave2.iter().map(|(_, t)| t.id.as_str()).collect();
		assert_eq!(ids, vec!["p1", "p3_disjoint"]);

		// Once `p1` finishes & merges, `p2_overlap` becomes eligible.
		update_convoy_task(&convoy.id, "p1", |t| {
			t.status = ConvoyTaskStatus::Completed;
		});
		let wave3 = claim_ready_wave(&convoy.id).unwrap();
		assert_eq!(wave3.len(), 1);
		assert_eq!(wave3[0].1.id, "p2_overlap");
	}

	#[test]
	fn attempt_is_serde_defaulted_and_bumped_on_claim() {
		let old_assignment: ConvoyAssignment = serde_json::from_value(serde_json::json!({
			"convoy_id": "convoy-legacy",
			"task_id": "legacy"
		}))
		.expect("legacy assignment without attempt");
		assert_eq!(old_assignment.attempt, 0);

		let convoy = create_convoy(
			"Attempt test",
			"Generation default",
			vec![ConvoyTaskSpec {
				id: "legacy".into(),
				title: "Legacy".into(),
				prompt: "do work".into(),
				role: None,
				depends_on: vec![],
				touch_paths: vec![],
				acceptance_filter: None,
				model: None,
				max_turns: None,
				contract: None,
				autonomy: None,
				tool_policy: None,
			}],
		)
		.expect("valid convoy");
		let mut value = serde_json::to_value(&convoy).expect("serializable convoy");
		value["tasks"][0]
			.as_object_mut()
			.expect("task object")
			.remove("attempt");
		let restored: Convoy = serde_json::from_value(value).expect("legacy convoy");
		assert_eq!(restored.tasks[0].attempt, 0);

		let wave = claim_ready_wave(&convoy.id).expect("claim");
		assert_eq!(wave[0].1.attempt, 1);
		assert_eq!(wave[0].1.status, ConvoyTaskStatus::Running);
	}
	#[test]
	fn create_convoy_preserves_task_tool_policy() {
		use crate::loop_v1::swarm::types::tool_exposure::TaskToolPolicy;

		let policy = TaskToolPolicy {
			native_tools: Some(vec!["read_file".into(), "grep".into()]),
			mcp_tools: Some(vec!["time".into()]),
		};
		let convoy = create_convoy(
			"Policy test",
			"Preserve tool policy in DAG",
			vec![ConvoyTaskSpec {
				id: "policy-task".into(),
				title: "Narrowed Task".into(),
				prompt: "do work".into(),
				role: Some("polecat".into()),
				depends_on: vec![],
				touch_paths: vec![],
				acceptance_filter: None,
				model: None,
				max_turns: None,
				contract: None,
				autonomy: None,
				tool_policy: Some(policy.clone()),
			}],
		)
		.expect("valid convoy");

		assert_eq!(convoy.tasks[0].tool_policy, Some(policy.sanitized()));

		let json = serde_json::to_string(&convoy).expect("serialize convoy");
		let roundtrip: Convoy = serde_json::from_str(&json).expect("deserialize convoy");
		assert_eq!(roundtrip.tasks[0].tool_policy, convoy.tasks[0].tool_policy);
	}
}
